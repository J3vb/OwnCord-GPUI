//! Sharing a screen or window: the picker (UI-156), and the card behind the
//! button while one is shared (UI-157).
//!
//! [`ScreenShares`] is one for the app: it knows what is shared, and in which
//! window the picker or the card is open. Each window draws them in slots of
//! its own.

mod card;
mod picker;

use std::rc::Rc;
use std::sync::Arc;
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
use owncord_client::{SettingGroup, SettingValue, SettingsStore};
use owncord_ui::{Key, Text, Theme};
use owncord_viewmodel::ViewModels;

use crate::CallActions;
use crate::preview::{PreviewPlace, PreviewSlot};
use card::ShareCard;
pub use picker::SharePicker;

/// How a share is sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShareChoice {
    /// What matters most.
    pub mode: ShareMode,
    /// Its size.
    pub quality: ShareQuality,
    /// Pictures a second: 15, 30 or 60.
    pub fps: u32,
    /// With its sound.
    pub sound: bool,
}

const MODES: [(ShareMode, Key, Key, &str); 2] = [
    (
        ShareMode::Detail,
        Key::ShareCrisp,
        Key::ShareCrispFor,
        "detail",
    ),
    (
        ShareMode::Motion,
        Key::ShareSmooth,
        Key::ShareSmoothFor,
        "motion",
    ),
];

const QUALITIES: [(ShareQuality, Key, Key, &str); 4] = [
    (ShareQuality::Low, Key::ShareLow, Key::Share720, "low"),
    (
        ShareQuality::Medium,
        Key::ShareMedium,
        Key::Share720,
        "medium",
    ),
    (ShareQuality::High, Key::ShareHigh, Key::Share1080, "high"),
    (
        ShareQuality::Source,
        Key::ShareSource,
        Key::ShareNative,
        "source",
    ),
];

const RATES: [u32; 3] = [15, 30, 60];

impl ShareChoice {
    /// As the settings have it.
    pub fn of(store: &SettingsStore) -> Self {
        let word = |key| match store.get(key) {
            Some(SettingValue::Text(word)) => word,
            _ => Arc::from(""),
        };
        let (mode, quality) = (word(registry::SHARE_MODE), word(registry::SHARE_QUALITY));
        Self {
            mode: (MODES.iter().find(|m| *m.3 == *mode)).map_or(ShareMode::Detail, |m| m.0),
            quality: (QUALITIES.iter().find(|q| *q.3 == *quality))
                .map_or(ShareQuality::High, |q| q.0),
            fps: word(registry::SHARE_FPS).parse().unwrap_or(30),
            sound: true,
        }
    }

    /// Another mode picked for a new share, with the size and rate the
    /// current client gives it: moving pictures keep the size, but are not
    /// sent in the lowest.
    #[must_use]
    pub fn with_mode(self, mode: ShareMode) -> Self {
        let quality = match (mode, self.quality) {
            (ShareMode::Detail, _) | (_, ShareQuality::Low) => ShareQuality::High,
            (ShareMode::Motion, quality) => quality,
        };
        Self {
            quality,
            ..self.running_in(mode)
        }
    }

    /// Another mode for the share that runs: the viewers keep its size.
    #[must_use]
    fn running_in(self, mode: ShareMode) -> Self {
        let fps = match mode {
            ShareMode::Detail => 30,
            ShareMode::Motion => 60,
        };
        Self { mode, fps, ..self }
    }

    /// The rate `fps` stands for: crisp text in the lowest quality has a rate
    /// of its own at 30.
    fn rate(self, fps: u32) -> u32 {
        match (self.quality, self.mode, fps) {
            (ShareQuality::Low, ShareMode::Detail, 30) => 5,
            _ => fps,
        }
    }

    fn share(self, source: ScreenSource, store: &SettingsStore) -> ScreenShare {
        let on = |key| store.get(key) == Some(SettingValue::Bool(true));
        ScreenShare {
            source,
            quality: self.quality,
            mode: self.mode,
            fps: self.fps,
            cursor: on(registry::SHARE_CURSOR),
            copy: on(registry::SHARE_COPY),
        }
    }
}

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
    /// The call: its server and channel.
    place: Option<(SessionId, ChannelId)>,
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
                if std::mem::replace(&mut this.place, place) != place {
                    this.close_picker(cx);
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
            left: None,
            place: voice.read(cx).place(),
            _follows: follows,
            _subscriptions: subs,
        }
    }

    fn on(&self, cx: &App) -> bool {
        self.models.read(cx).voice.read(cx).screen() != ScreenShareState::Off
    }

    /// The share button of `place` is pressed: the picker opens, or while a
    /// screen is shared the card above the button, or that one closes.
    pub fn press(&mut self, place: PreviewPlace, window: &mut Window, cx: &mut Context<Self>) {
        let on = self.on(cx);
        if !self.models.read(cx).voice.read(cx).held() {
            // It goes on once the lost call is back, unless it stops now.
            if on {
                self.stop(cx);
            }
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
        let card = cx.new(|cx| ShareCard::new(models, actions, shares.downgrade(), window, cx));
        self.card = Some((place, window.window_handle().window_id(), card));
        cx.notify();
    }

    /// Opens the picker in `window`; to `change` only what is shared. Where
    /// the desktop picks, its dialog opens at once.
    fn pick(&mut self, change: bool, window: &mut Window, cx: &mut Context<Self>) {
        let before = self.shared.as_ref().filter(|_| change);
        let mut choice =
            before.map_or_else(|| ShareChoice::of(&self.actions.store()), |s| s.choice);
        if let Some(source) = self.actions.desktop_picks() {
            // It would be all of this computer's sound: only when the user
            // says so, on the card.
            choice.sound &= before.is_some();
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
            let mut picker = SharePicker::new(models, actions, shares, (choice, source), cx);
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
        if self.card.take().is_some() {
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

    /// Shares `source` from now on, also in place of another one.
    fn share(
        &mut self,
        source: ScreenSource,
        name: SharedString,
        choice: ShareChoice,
        cx: &mut Context<Self>,
    ) {
        let share = choice.share(source, &self.actions.store());
        let next = Shared {
            share,
            name,
            choice,
        };
        let on = self.on(cx);
        let before = self.shared.replace(next).filter(|_| on);
        match before {
            Some(before) => {
                self.earlier
                    .retain(|s| s.share.source != before.share.source);
                self.earlier.push(before);
            }
            None => self.earlier.clear(),
        }
        self.actions.share_screen(Some(share), choice.sound, cx);
        cx.notify();
    }

    /// The source `picked` does not work, and `kept` is still shared.
    fn go_back(&mut self, picked: ScreenSource, kept: ScreenSource, cx: &mut Context<Self>) {
        if self.shared.as_ref().map(|s| s.share.source) == Some(picked)
            && let Some(at) = self.earlier.iter().position(|s| s.share.source == kept)
        {
            self.shared = Some(self.earlier.remove(at));
            cx.notify();
        }
    }

    /// Goes on with what is shared in another way.
    fn set_choice(&mut self, choice: ShareChoice, cx: &mut Context<Self>) {
        if let Some(Shared { share, name, .. }) = self.shared.clone() {
            self.share(share.source, name, choice, cx);
        }
    }

    /// The pointer and the small copy follow the settings while something is
    /// shared.
    fn follow_settings(&mut self, cx: &mut Context<Self>) {
        let on = self.on(cx);
        let Some(Shared { share, choice, .. }) = self.shared.as_ref().filter(|_| on) else {
            return;
        };
        let choice = *choice;
        if choice.share(share.source, &self.actions.store()) != *share {
            self.set_choice(choice, cx);
        }
    }

    fn stop(&mut self, cx: &mut Context<Self>) {
        self.actions.share_screen(None, false, cx);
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

/// A row of choices of which one is picked.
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
            .relative()
            .flex_1()
            .min_w_0()
            .py(px(5.))
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .text_center()
            .cursor_pointer()
            .when(i > 0, |d| d.border_l_1().border_color(c.border_strong))
            .bg(if on { c.bg_active } else { c.bg_input })
            .hover(move |s| s.bg(c.bg_active))
            .text_color(if on { c.header_primary } else { c.text_muted })
            .child(
                div()
                    .text_size(t.text.sm)
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(option.name),
            )
            .children(option.note.map(|note| {
                div()
                    .text_size(px(11.))
                    .text_color(c.text_muted)
                    .child(note)
            }))
            .when(on, |d| d.child(crate::bar::in_use(cx)))
            .on_click(move |_, _, cx| pick(option.value, cx))
    });
    div()
        .flex()
        .rounded(t.radius.sm)
        .border_1()
        .border_color(c.border_strong)
        .overflow_hidden()
        .children(cells)
}

fn words(key: Key) -> SharedString {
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
fn rate_text(fps: u32) -> SharedString {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_settings_choose_what_the_picker_starts_with() {
        let store = SettingsStore::new();
        let first = ShareChoice {
            mode: ShareMode::Detail,
            quality: ShareQuality::High,
            fps: 30,
            sound: true,
        };
        assert_eq!(ShareChoice::of(&store), first);
        for (key, word) in [
            (registry::SHARE_MODE, "motion"),
            (registry::SHARE_QUALITY, "source"),
            (registry::SHARE_FPS, "60"),
        ] {
            store.set(key, SettingValue::Text(word.into())).unwrap();
        }
        let now = ShareChoice {
            mode: ShareMode::Motion,
            quality: ShareQuality::Source,
            fps: 60,
            sound: true,
        };
        assert_eq!(ShareChoice::of(&store), now);
        assert_eq!(now.with_mode(ShareMode::Detail), first);
    }

    /// A game goes out as large as before the press on "Smooth motion".
    #[test]
    fn smooth_motion_keeps_the_size() {
        let sent = |mode, quality, fps| ShareChoice {
            mode,
            quality,
            fps,
            sound: true,
        };
        let (detail, motion) = (ShareMode::Detail, ShareMode::Motion);
        for quality in [
            ShareQuality::Medium,
            ShareQuality::High,
            ShareQuality::Source,
        ] {
            let text = sent(detail, quality, 30);
            assert_eq!(text.with_mode(motion), sent(motion, quality, 60));
            // While it is shared, there and back.
            assert_eq!(text.running_in(motion), sent(motion, quality, 60));
            assert_eq!(text.running_in(motion).running_in(detail), text);
        }
        let low = sent(detail, ShareQuality::Low, 15);
        assert_eq!(low.with_mode(motion).quality, ShareQuality::High);
        assert_eq!(low.running_in(motion).quality, ShareQuality::Low);
    }

    #[test]
    fn a_window_that_shows_nothing_is_to_be_opened() {
        use ScreenShareState::{NoPicture, On, Starting};
        assert_eq!(waits_for(Starting, false), Some(Key::ShareStarting));
        assert_eq!(waits_for(On, true), None);
        // Black goes out in place of the window before it.
        for picture in [true, false] {
            assert_eq!(waits_for(NoPicture, picture), Some(Key::ShareOpenWindow));
        }
    }

    #[test]
    fn crisp_text_in_the_lowest_quality_says_its_own_rate() {
        let low = ShareChoice {
            mode: ShareMode::Detail,
            quality: ShareQuality::Low,
            fps: 30,
            sound: true,
        };
        assert_eq!(RATES.map(|fps| low.rate(fps)), [15, 5, 60]);
        let moving = ShareChoice {
            mode: ShareMode::Motion,
            ..low
        };
        assert_eq!(moving.rate(30), 30);
    }
}
