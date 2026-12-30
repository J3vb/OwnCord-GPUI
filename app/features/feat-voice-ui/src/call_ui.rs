//! The parts of the call the server shell shows ([`CallUi`]), and what each
//! window with a call draws of the user's own.

use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyView, App, AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render,
    Styled as _, Window, div,
};
use owncord_client::types::{SessionId, UserId};
use owncord_client::{SettingValue, SettingsStore};
use owncord_ui::CardButton;

use crate::music::{self, Music};
use crate::preview::{self, CameraPreview, PreviewPlace};
use crate::share::{self, ScreenShares};

/// Builds a view, once per window.
pub type Build = Rc<dyn Fn(&mut Window, &mut App) -> AnyView>;

/// Builds the volumes of what one person shares, for in their volume menu.
pub type BuildVolumes = Rc<dyn Fn(SessionId, UserId, &mut Window, &mut App) -> AnyView>;
/// A button's handler.
pub type OnPress = Rc<dyn Fn(&mut Window, &mut App)>;
/// Keeps a width in pixels.
pub type KeepLength = Rc<dyn Fn(u32, &mut App)>;
/// Keeps a choice.
pub type KeepChoice = Rc<dyn Fn(bool, &mut App)>;

/// The parts of the call the server shell shows.
#[derive(Clone)]
pub struct CallUi {
    /// The call view, for the main pane.
    pub view: Build,
    /// Its tiles alone, for the panel of a DM's call.
    pub tiles: Build,
    /// The camera preview and the card of the shared screen, for above the
    /// voice panel; it draws nothing while they are closed or shown in the
    /// call view.
    pub preview: Build,
    /// The voice panel's camera button is pressed.
    pub camera: OnPress,
    /// The voice panel's share button is pressed; `None` where no screen can
    /// be shared.
    pub screen: Option<OnPress>,
    /// That button, for the card above it.
    pub share_button: Entity<CardButton>,
    /// The voice panel's music button is pressed.
    pub music: OnPress,
    /// Whose music the user listens to, for in the voice panel; it draws
    /// nothing while they listen to nobody.
    pub listening: Build,
    /// The switch of strong noise suppression, for in the voice panel.
    pub noise: Build,
    /// The pickers of what to share, for over the whole window; it draws
    /// nothing while both are closed.
    pub picker: Build,
    /// The screen the user watches while the main pane shows something else,
    /// for over the whole window; it draws nothing without one.
    pub mini: Build,
    /// How loud what a person shares plays, for in their volume menu; it
    /// draws nothing while they share no sound in the user's call.
    pub volumes: BuildVolumes,
    /// Keeps the width of the chat beside the call, in pixels.
    pub keep_width: KeepLength,
    /// The user showed or hid the chat beside the call.
    pub keep_chat: KeepChoice,
    /// Keeps the height of the panel of a DM's call, in pixels; 0 is its own.
    pub keep_dm_height: KeepLength,
}

/// Keeps a length as the setting `key`.
pub(crate) fn keep_length(store: &Arc<SettingsStore>, key: &'static str) -> KeepLength {
    let store = Arc::clone(store);
    Rc::new(move |length, _| {
        // The registry holds it to what it takes.
        store.set(key, SettingValue::Int(i64::from(length))).ok();
    })
}

/// Keeps a choice as the setting `key`.
pub(crate) fn keep_choice(store: &Arc<SettingsStore>, key: &'static str) -> KeepChoice {
    let store = Arc::clone(store);
    Rc::new(move |on, _| {
        // The key takes a bool, so it is taken.
        store.set(key, SettingValue::Bool(on)).ok();
    })
}

/// What the user sends into the call themselves: one of each for the app,
/// which every window with a call draws.
#[derive(Clone)]
pub(crate) struct Own {
    pub(crate) preview: Entity<CameraPreview>,
    pub(crate) shares: Entity<ScreenShares>,
    pub(crate) music: Entity<Music>,
}

/// Where a window draws the pickers of what to share: over everything in it.
pub(crate) struct Pickers {
    screen: Entity<share::PickerSlot>,
    music: Entity<music::PickerSlot>,
}

impl Pickers {
    /// Those of `window`.
    pub(crate) fn new(own: &Own, window: &Window, cx: &mut App) -> Entity<Self> {
        let screen = share::PickerSlot::new(&own.shares, window, cx);
        let music = music::PickerSlot::new(&own.music, window, cx);
        cx.new(|_| Self { screen, music })
    }
}

impl Render for Pickers {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .absolute()
            .inset_0()
            .child(self.screen.clone())
            .child(self.music.clone())
    }
}

/// The camera preview and the share card of `place`.
pub(crate) fn above_buttons(
    Own {
        preview, shares, ..
    }: &Own,
    place: PreviewPlace,
    window: &Window,
    cx: &mut App,
) -> Entity<share::AboveButtons> {
    let preview = preview::PreviewSlot::new(preview.clone(), place, window, cx);
    let card = share::CardSlot::new(shares, place, cx);
    cx.new(|_| share::AboveButtons { preview, card })
}
