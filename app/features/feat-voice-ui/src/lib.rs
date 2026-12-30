//! `feat-voice-ui` (L5): the call view (`docs/design/UI-68.md`): the
//! cameras and shared screens of the call as tiles, on a stage or in a
//! grid, with the call's buttons below; and the camera preview (UI-72).
//!
//! The server shell shows both in places of its own ([`CallUi`]); it does
//! not know this crate.
//!
//! Never: imports another feature; holds business rules (they live in
//! `owncord-viewmodel`'s `CallGrid` and `owncord-client`).

pub mod actions;
mod call_ui;
mod follow;
mod key_bindings;
pub mod music;
mod noise;
mod people;
pub mod popout;
pub mod preview;
pub mod share;
pub mod view;

use std::rc::Rc;
use std::sync::Arc;

use gpui::{AnyView, App, AppContext as _, Entity, Window};
use owncord_client::settings::registry;
use owncord_viewmodel::ViewModels;

pub use actions::{CallActions, EachPreview};
pub use call_ui::{Build, BuildVolumes, CallUi, KeepChoice, KeepLength, OnPress};
pub(crate) use call_ui::{Own, Pickers, above_buttons, keep_choice, keep_length};
use follow::{camera_on, follow_choices, follow_watching};
pub use key_bindings::{CALL_CONTEXT, ToggleCamera, ToggleFullScreen, bind_keys};
use key_bindings::{CameraOffOrPaste, paste};
pub use music::Music;
use noise::NoiseButton;
use people::shared_volumes::PersonVolumes;
pub use preview::{CameraCheck, CameraPreview, PreviewPlace};
pub use share::ScreenShares;
pub use view::call_view::CallView;
use view::mini;
pub use view::surface::Surface;

/// Starts the call's screens: they follow the settings, and the server
/// learns whose screens are watched.
pub fn init(models: &Entity<ViewModels>, actions: Rc<dyn CallActions>, cx: &mut App) -> CallUi {
    bind_keys(cx);
    view::surface::awake::init(Rc::clone(&actions), cx);
    follow_choices(&actions.store(), models, cx);
    follow_watching(models, Rc::clone(&actions), cx);
    let store = actions.store();
    let preview = cx.new(|cx| CameraPreview::new(models.clone(), Rc::clone(&actions), cx));
    let shares = cx.new(|cx| ScreenShares::new(models.clone(), Rc::clone(&actions), cx));
    let music = cx.new(|cx| Music::new(models.clone(), Rc::clone(&actions), cx));
    let own = Own {
        preview: preview.clone(),
        shares: shares.clone(),
        music: music.clone(),
    };
    popout::init(models, &actions, &own, cx);
    {
        // Above the button that is on the screen.
        let (models, preview) = (models.clone(), preview.clone());
        cx.on_action(move |_: &ToggleCamera, cx| {
            let m = models.read(cx);
            if !m.voice.read(cx).held() {
                // Outside a call the keys paste, which here is plain text.
                return paste(cx);
            }
            let place = if m.call_grid.read(cx).out() {
                PreviewPlace::CallWindow
            } else if m.call_open(cx) {
                PreviewPlace::CallView
            } else {
                PreviewPlace::Panel
            };
            preview.update(cx, |p, cx| p.press(place, cx));
        });
    }
    {
        let (models, actions) = (models.clone(), Rc::clone(&actions));
        cx.on_action(move |_: &CameraOffOrPaste, cx| {
            if camera_on(&models, cx) {
                actions.set_camera(false, cx);
            } else {
                paste(cx);
            }
        });
    }
    let view = |at: PreviewPlace| {
        let (models, actions) = (models.clone(), Rc::clone(&actions));
        let own = own.clone();
        Rc::new(move |window: &mut Window, cx: &mut App| {
            let (models, actions, own) = (models.clone(), Rc::clone(&actions), own.clone());
            AnyView::from(cx.new(|cx| CallView::new(models, actions, own, at, window, cx)))
        }) as Build
    };
    let (view, tiles) = (view(PreviewPlace::CallView), view(PreviewPlace::DmPanel));
    let screen = actions.can_share_screens().then(|| {
        let shares = shares.clone();
        Rc::new(move |window: &mut Window, cx: &mut App| {
            shares.update(cx, |s, cx| s.press(PreviewPlace::Panel, window, cx));
        }) as OnPress
    });
    let share_button = shares.read(cx).button(PreviewPlace::Panel).clone();
    let noise = Arc::clone(&store);
    let mini = (models.clone(), actions);
    let shared = (models.clone(), music.clone());
    let (slots, pickers) = (own.clone(), own);
    let (press_music, bar) = (music.clone(), music);
    CallUi {
        view,
        tiles,
        preview: Rc::new(move |window, cx| {
            above_buttons(&slots, PreviewPlace::Panel, window, cx).into()
        }),
        camera: Rc::new(move |_, cx| {
            preview.update(cx, |p, cx| p.press(PreviewPlace::Panel, cx));
        }),
        screen,
        share_button,
        music: Rc::new(move |window, cx| {
            press_music.update(cx, |m, cx| m.press(window, cx));
        }),
        listening: Rc::new(move |_, cx| music::ListeningBar::new(&bar, cx).into()),
        noise: Rc::new(move |_, cx| NoiseButton::new(Arc::clone(&noise), cx).into()),
        picker: Rc::new(move |window, cx| Pickers::new(&pickers, window, cx).into()),
        mini: Rc::new(move |window, cx| {
            mini::MiniPlayer::new(&mini.0, Rc::clone(&mini.1), window, cx).into()
        }),
        volumes: Rc::new(move |session, user, window, cx| {
            PersonVolumes::new(&shared.0, &shared.1, (session, user), window, cx).into()
        }),
        keep_width: keep_length(&store, registry::CALL_CHAT_WIDTH),
        keep_chat: keep_choice(&store, registry::CALL_CHAT),
        keep_dm_height: keep_length(&store, registry::DM_CALL_HEIGHT),
    }
}
