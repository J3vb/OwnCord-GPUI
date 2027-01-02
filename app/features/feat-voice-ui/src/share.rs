//! Sharing a screen or window: the picker (UI-156), and the card behind the
//! button while one is shared (UI-157).
//!
//! [`ScreenShares`] is one for the app: it knows what is shared, and in which
//! window the picker or the card is open. Each window draws them in slots of
//! its own.

mod card;
mod choice;
mod marks;
mod picker;
mod running;
mod sending;

use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
    App, AppContext as _, Context, ElementId, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, Task, Window, WindowId, div, prelude::FluentBuilder as _, px,
};
use owncord_client::settings::registry;
use owncord_client::types::{
    ChannelId, ScreenShare, ScreenShareProblem, ScreenShareState, ScreenSource, SessionId,
    ShareMode, ShareQuality,
};
use owncord_client::{SettingGroup, SettingValue};
use owncord_ui::toast::withdraw;
use owncord_ui::voice::extra_text;
use owncord_ui::{CardButton, Key, Text, Theme, Toast, ToastKind};
use owncord_viewmodel::{CallExtra, ViewModels};

use crate::actions::CallActions;
use crate::preview::{PreviewPlace, PreviewSlot};
use card::ShareCard;
pub use choice::ShareChoice;
use choice::{MODES, QUALITIES, RATES};
pub(crate) use marks::{live_pill, pill, sound_words, what_text};
pub use picker::SharePicker;

/// What this client shares, as the user asked for it.
#[derive(Debug, Clone)]
struct Shared {
    /// What the call was asked last.
    share: ScreenShare,
    /// The window's title, or which screen; empty where only the desktop
    /// knows.
    name: SharedString,
    choice: ShareChoice,
}

/// A press this soon after a click outside the card closed it is that same
/// click, on the button that opens it.
const SAME_CLICK: Duration = Duration::from_millis(400);

/// The words for why no screen is shared.
pub fn problem_text(problem: ScreenShareProblem) -> Text {
    Text::new(match problem {
        ScreenShareProblem::Unsupported => Key::ShareUnsupported,
        ScreenShareProblem::NoPipeWirePart => Key::ShareNoPipeWirePart,
        ScreenShareProblem::Gone => Key::ShareGone,
        ScreenShareProblem::NotAllowed => Key::ShareNotAllowed,
        ScreenShareProblem::NotSent => Key::ShareNotSent,
        ScreenShareProblem::Stopped => Key::ShareStopped,
        _ => Key::ShareFailed,
    })
}

/// What to say on the user's own picture; `None` while that has a `picture`
/// for the others to see.
pub(crate) fn waits_for(state: ScreenShareState, picture: bool) -> Option<Key> {
    match state {
        ScreenShareState::NoPicture => Some(Key::ShareOpenWindow),
        _ => (!picture).then_some(Key::ShareStarting),
    }
}

/// The user's own shared screen: its picker and its card.
pub struct ScreenShares {
    models: Entity<ViewModels>,
    actions: Rc<dyn CallActions>,
    shared: Option<Shared>,
    /// What was shared before that without a break: one of them is shared
    /// again when the next one does not work.
    earlier: Vec<Shared>,
    picker: Option<(WindowId, Entity<SharePicker>)>,
    card: Option<(PreviewPlace, WindowId, Entity<ShareCard>)>,
    /// The share button of each place.
    buttons: [Entity<CardButton>; 3],
    /// The call: its server and channel.
    place: Option<(SessionId, ChannelId)>,
    /// Whether a screen was shared at the last change.
    was_on: bool,
    /// When a click outside closed the card.
    left: Option<Instant>,
    _follows: Task<()>,
    _subscriptions: Vec<Subscription>,
}

impl ScreenShares {
    /// Nothing shared, nothing open.
    pub fn new(
        models: Entity<ViewModels>,
        actions: Rc<dyn CallActions>,
        cx: &mut Context<Self>,
    ) -> Self {
        let voice = models.read(cx).voice.clone();
        let me = cx.weak_entity();
        let mut settings = actions.store().subscribe(SettingGroup::Voice);
        let follows = cx.spawn(async move |this, cx| {
            while settings.changed().await.is_ok() {
                if this.update(cx, Self::follow_settings).is_err() {
                    return;
                }
            }
        });
        let subs = vec![
            cx.observe(&voice, |this: &mut Self, voice, cx| {
                let (place, on, kept) = {
                    let voice = voice.read(cx);
                    let on = voice.screen() != ScreenShareState::Off;
                    (voice.place(), on, voice.share_kept())
                };
                if let Some((picked, kept)) = kept {
                    this.go_back(picked, kept, cx);
                }
                let elsewhere = std::mem::replace(&mut this.place, place) != place;
                if elsewhere {
                    this.close_picker(cx);
                }
                let started = !std::mem::replace(&mut this.was_on, on) && on;
                if elsewhere || started {
                    // Nothing to share again.
                    withdraw(Text::new(Key::ShareLost), cx);
                }
                if !on {
                    this.close_card(cx);
                }
            }),
            cx.on_window_closed(move |cx, window| {
                me.update(cx, |this, cx| {
                    if this.picker.as_ref().is_some_and(|p| p.0 == window) {
                        this.close_picker(cx);
                    }
                    if this.card.as_ref().is_some_and(|c| c.1 == window) {
                        this.close_card(cx);
                    }
                })
                .ok();
            }),
        ];
        Self {
            models,
            actions,
            shared: None,
            earlier: Vec::new(),
            picker: None,
            card: None,
            buttons: std::array::from_fn(|_| CardButton::new(cx)),
            left: None,
            place: voice.read(cx).place(),
            was_on: false,
            _follows: follows,
            _subscriptions: subs,
        }
    }

    /// The share button of `place`.
    pub(crate) fn button(&self, place: PreviewPlace) -> &Entity<CardButton> {
        let [panel, view, window] = &self.buttons;
        match place {
            // The card shows above the voice panel for both.
            PreviewPlace::Panel | PreviewPlace::DmPanel => panel,
            PreviewPlace::CallView => view,
            PreviewPlace::CallWindow => window,
        }
    }

    fn on(&self, cx: &App) -> bool {
        self.models.read(cx).voice.read(cx).screen() != ScreenShareState::Off
    }

    /// The share button of `place` is pressed: the picker opens, or while a
    /// screen is shared the card above the button, or that one closes.
    pub fn press(&mut self, place: PreviewPlace, window: &mut Window, cx: &mut Context<Self>) {
        let on = self.on(cx);
        let voice = self.models.read(cx).voice.read(cx);
        if voice.why_off(CallExtra::Screen).is_some() {
            return;
        }
        if !voice.held() {
            // It goes on once the lost call is back, unless it stops now.
            self.stop(cx);
            return;
        }
        if !on {
            self.pick(false, window, cx);
            return;
        }
        let now = cx.background_executor().now();
        let same = (self.left.take()).is_some_and(|at| now.duration_since(at) < SAME_CLICK);
        if same || self.card.as_ref().is_some_and(|c| c.0 == place) {
            self.close_card(cx);
            return;
        }
        let shares = cx.entity();
        let (models, actions) = (self.models.clone(), Rc::clone(&self.actions));
        self.close_card(cx);
        let button = self.button(place).clone();
        button.update(cx, |b, cx| b.set_open(true, cx));
        let card =
            cx.new(|cx| ShareCard::new(models, actions, (shares.downgrade(), button), window, cx));
        self.card = Some((place, window.window_handle().window_id(), card));
        cx.notify();
    }

    /// The screen share key: stops, or opens the picker in `window`.
    pub(crate) fn toggle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.on(cx) {
            self.stop(cx);
        } else {
            self.pick_new(window, cx);
        }
    }

    /// "Share again": opens the picker, or says why that is not possible.
    pub(crate) fn pick_again(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let why = self.models.read(cx).voice.read(cx);
        if let Some(why) = why.why_off(CallExtra::Screen) {
            let text = Text::new(extra_text(CallExtra::Screen, false, Some(why)));
            Toast::new(ToastKind::Error, text).show_in_call(cx);
            return;
        }
        self.pick_new(window, cx);
    }

    /// Opens the picker in `window` when nothing is shared.
    fn pick_new(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.on(cx) {
            return;
        }
        let voice = self.models.read(cx).voice.read(cx);
        let can = voice.held() && voice.why_off(CallExtra::Screen).is_none();
        if can && self.picker.is_none() {
            self.pick(false, window, cx);
        }
    }

    /// Stops what is shared, if anything is.
    pub(crate) fn stop_if_on(&mut self, cx: &mut Context<Self>) {
        if self.on(cx) {
            self.stop(cx);
        }
    }

    /// Opens the picker in `window`; to `change` only what is shared. Where
    /// the desktop picks, its dialog opens at once. The one of Windows, when
    /// the user wants that, comes after the picker's choices.
    fn pick(&mut self, change: bool, window: &mut Window, cx: &mut Context<Self>) {
        let before = self.shared.as_ref().filter(|_| change);
        let store = self.actions.store();
        let mut choice = before.map_or_else(|| ShareChoice::of(&store), |s| s.choice);
        let only = self.actions.desktop_picks(false);
        let wanted = store.get(registry::SHARE_WINDOWS_PICKER) == Some(SettingValue::Bool(true));
        let asks = only.or_else(|| wanted.then(|| self.actions.desktop_picks(true))?);
        if asks.is_some() {
            // It would be all of this computer's sound: only when the user
            // says so.
            let all = |s: &Shared| matches!(s.share.source, ScreenSource::Desktop { .. });
            choice.sound &= before.is_some_and(all);
        }
        if let Some(source) = asks.filter(|_| only.is_some() || change) {
            self.close_card(cx);
            self.share(source, SharedString::default(), choice, cx);
            return;
        }
        let source = before.map(|s| s.share.source);
        let shares = cx.entity().downgrade();
        let (models, actions) = (self.models.clone(), Rc::clone(&self.actions));
        // From the card the focus goes back to what had it before that.
        let back = self.card.as_ref().map(|c| c.2.clone());
        let back = back.and_then(|card| card.update(cx, |c, _| c.back()));
        let picker = cx.new(|cx| {
            let mut picker = SharePicker::new(models, actions, shares, (choice, source, asks), cx);
            picker.open(back, window, cx);
            picker
        });
        self.close_card(cx);
        self.picker = Some((window.window_handle().window_id(), picker));
        cx.notify();
    }

    fn close_picker(&mut self, cx: &mut Context<Self>) {
        if self.picker.take().is_some() {
            cx.notify();
        }
    }

    fn close_card(&mut self, cx: &mut Context<Self>) {
        if let Some((place, ..)) = self.card.take() {
            let button = self.button(place).clone();
            button.update(cx, |b, cx| b.set_open(false, cx));
            cx.notify();
        }
    }

    /// Closes the card of `place`, whose window or view goes.
    pub(crate) fn left(&mut self, place: PreviewPlace, cx: &mut Context<Self>) {
        if self.card.as_ref().is_some_and(|c| c.0 == place) {
            self.close_card(cx);
        }
    }

    fn clicked_outside(&mut self, cx: &mut Context<Self>) {
        self.left = Some(cx.background_executor().now());
        self.close_card(cx);
    }
}

/// Where a window draws the picker: over everything in it.
pub struct PickerSlot {
    shares: Entity<ScreenShares>,
    window: WindowId,
    _subscription: Subscription,
}

impl PickerSlot {
    /// The slot of `window`.
    pub fn new(shares: &Entity<ScreenShares>, window: &Window, cx: &mut App) -> Entity<Self> {
        cx.new(|cx| Self {
            _subscription: cx.observe(shares, |_, _, cx| cx.notify()),
            shares: shares.clone(),
            window: window.window_handle().window_id(),
        })
    }
}

impl Render for PickerSlot {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let here = (self.shares.read(cx).picker.as_ref()).filter(|p| p.0 == self.window);
        let Some((_, picker)) = here else {
            return div().into_any_element();
        };
        let focus = picker.read(cx).keys();
        owncord_ui::dialog::modal(Theme::of(cx), "share-picker", &focus, picker.clone())
    }
}

/// Where the card shows, above the button of one place.
pub struct CardSlot {
    shares: Entity<ScreenShares>,
    place: PreviewPlace,
    _subscription: Subscription,
}

impl CardSlot {
    /// The slot of `place`.
    pub fn new(shares: &Entity<ScreenShares>, place: PreviewPlace, cx: &mut App) -> Entity<Self> {
        cx.new(|cx| Self {
            _subscription: cx.observe(shares, |_, _, cx| cx.notify()),
            shares: shares.clone(),
            place,
        })
    }
}

impl Render for CardSlot {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let card = self.shares.read(cx).card.as_ref();
        let card = card.filter(|c| c.0 == self.place).map(|c| c.2.clone());
        div().children(card)
    }
}

/// One of a row of choices.
struct Segment<T> {
    value: T,
    name: SharedString,
    note: Option<SharedString>,
}

/// A row of choices of which one is picked, in the look of `.vw-quality` in
/// J3vb/OwnCord (AGPL-3.0) `Client/src/styles/app/voice-widget.css`.
fn segments<T: Copy + PartialEq + 'static>(
    id: &'static str,
    options: Vec<Segment<T>>,
    now: T,
    pick: impl Fn(T, &mut App) + 'static,
    cx: &App,
) -> gpui::Div {
    let t = *Theme::of(cx);
    let c = t.colors;
    let pick = Rc::new(pick);
    let cells = options.into_iter().enumerate().map(move |(i, option)| {
        let (on, pick) = (option.value == now, Rc::clone(&pick));
        owncord_ui::pressable(div().id(ElementId::from((id, i))), cx)
            .debug_selector(move || format!("{id}-{i}"))
            .flex_1()
            .min_w_0()
            .px(px(2.))
            .py(px(5.))
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .text_center()
            .rounded(t.radius.sm)
            .cursor_pointer()
            .map(|d| {
                if on {
                    d.bg(c.accent)
                        .text_color(c.on_accent)
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                } else {
                    d.text_color(c.text_muted)
                        .hover(move |s| s.bg(c.bg_hover).text_color(c.text_normal))
                }
            })
            .child(option.name)
            .children(
                option
                    .note
                    .map(|note| div().text_size(t.text.xxs).child(note)),
            )
            .on_click(move |_, _, cx| pick(option.value, cx))
    });
    div()
        .flex()
        .gap(px(3.))
        .p(px(3.))
        .rounded(t.radius.sm)
        .border_1()
        .border_color(c.border)
        .bg(c.bg_tertiary)
        .text_size(t.text.xs)
        .children(cells)
}

pub(crate) fn words(key: Key) -> SharedString {
    Text::new(key).resolve()
}

fn modes(notes: bool) -> Vec<Segment<ShareMode>> {
    MODES
        .iter()
        .map(|(value, name, note, _)| Segment {
            value: *value,
            name: words(*name),
            note: notes.then(|| words(*note)),
        })
        .collect()
}

fn qualities(choice: ShareChoice, notes: bool) -> Vec<Segment<ShareQuality>> {
    QUALITIES
        .iter()
        .map(|(value, name, note, _)| Segment {
            value: *value,
            name: words(*name),
            note: notes.then(|| {
                let slow = *value == ShareQuality::Low && choice.mode == ShareMode::Detail;
                words(if slow { Key::Share720Slow } else { *note })
            }),
        })
        .collect()
}

/// "1080p".
fn size_text(quality: ShareQuality) -> SharedString {
    let found = QUALITIES.iter().find(|q| q.0 == quality);
    words(found.map_or(Key::ShareNative, |q| q.2))
}

/// "60 fps".
pub(crate) fn rate_text(fps: u32) -> SharedString {
    Text::new(Key::ShareFps)
        .arg("fps", fps.to_string())
        .resolve()
}

/// The slots of the camera preview and of the share card, one above the
/// other.
pub(crate) struct AboveButtons {
    pub(crate) preview: Entity<PreviewSlot>,
    pub(crate) card: Entity<CardSlot>,
}

impl Render for AboveButtons {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .gap(Theme::of(cx).space.s2)
            .child(self.preview.clone())
            .child(self.card.clone())
    }
}
