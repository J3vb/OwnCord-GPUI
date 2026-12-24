//! Playing animations (UI-24): one plays while it is on screen and the
//! window is active, for ten seconds, then shows a play button; with reduced
//! motion or "Animate GIFs" off it shows its first frame and plays while hovered. The rules follow
//! OwnCord `Client/src/features/messaging/content/mediaVisibility.ts`.
//!
//! A [`GifPlayer`] lives as long as its picture is drawn in consecutive
//! frames, so a row that scrolls away for good stops its decoding.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Context, ElementId, Entity, FontWeight, Global, InteractiveElement as _,
    IntoElement as _, MouseButton, ParentElement as _, RenderImage,
    StatefulInteractiveElement as _, Styled as _, Subscription, Task, Window, canvas, div, px,
};
use owncord_client::images::ImageKey;
use owncord_ui::kit::{IconName, icon, tooltip};
use owncord_ui::{Key, Text, Theme};

use owncord_services::Pictures;

/// How long an animation in a message plays.
const PLAYS_FOR: Duration = Duration::from_secs(10);
/// How often, and how many times, a frame that was not painted is looked at
/// again before its picture counts as off screen.
const LOOK_EVERY: Duration = Duration::from_millis(50);
const LOOKS: u32 = 10;

/// Where an animation shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Place {
    /// A picture of a message: a GIF mark and a play or pause button.
    Message,
    /// A sticker: no mark, and hovering plays it again.
    Sticker,
    /// A picker's cell, or the GIF that waits in a message box: as a sticker,
    /// without a play button, so a click always picks.
    Picker,
    /// The viewer: plays for as long as it is open.
    Viewer,
}

/// Why an animation plays.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cause {
    OnScreen,
    Hover,
    Button,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    /// Shows the first frame; plays once it is on screen.
    Waiting,
    /// Plays, or holds still while the window is not active.
    Playing(Cause),
    /// Played its time or paused by the reader; shows its last frame.
    Stopped,
}

struct AnimateGifs(bool);

impl Global for AnimateGifs {}

/// Sets whether GIFs and stickers play by themselves (Text & images); they
/// do until set. The caller redraws the messages.
pub fn set_animate_gifs(on: bool, cx: &mut App) {
    cx.set_global(AnimateGifs(on));
}

/// One animation on screen.
pub(super) struct GifPlayer {
    key: ImageKey,
    place: Place,
    state: State,
    /// The frame on show; none shows the first one, from the store.
    frame: Option<Arc<RenderImage>>,
    played: Duration,
    /// Whether the last frame was painted inside the visible area.
    seen: Rc<Cell<bool>>,
    active: bool,
    hovered: bool,
    /// [`Pictures::consent_round`] when the picture was last painted.
    round: u64,
    task: Option<Task<()>>,
    _subscriptions: [Subscription; 2],
}

/// The player of the animation `key` that `owner` shows; `None` without one.
pub(super) fn player(
    key: Option<ImageKey>,
    owner: &str,
    place: Place,
    window: &mut Window,
    cx: &mut App,
) -> Option<Entity<GifPlayer>> {
    let key = key?;
    let id = ElementId::Name(format!("gif-{owner}-{key:?}").into());
    Some(window.use_keyed_state(id, cx, |window, cx| GifPlayer::new(key, place, window, cx)))
}

impl GifPlayer {
    fn new(key: ImageKey, place: Place, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let activation = cx.observe_window_activation(window, |this, window, cx| {
            this.set_active(window.is_window_active(), cx);
        });
        let release = cx.on_release(|this, cx| {
            if let Some(frame) = this.frame.take() {
                cx.drop_image(frame, None);
            }
        });
        Self {
            key,
            place,
            state: State::Waiting,
            frame: None,
            played: Duration::ZERO,
            seen: Rc::default(),
            active: window.is_window_active(),
            hovered: false,
            round: Pictures::consent_round(cx),
            task: None,
            _subscriptions: [activation, release],
        }
    }

    /// Whether it plays without the pointer on it. The reader opened the
    /// viewer to look at this one, so only reduced motion holds it there.
    fn plays_alone(&self, cx: &App) -> bool {
        let on = cx.try_global::<AnimateGifs>().is_none_or(|a| a.0);
        !cx.reduce_motion() && (on || self.place == Place::Viewer)
    }

    /// The frame to draw; `None` while the first one shows.
    pub(super) fn frame(&self) -> Option<Arc<RenderImage>> {
        self.frame.clone()
    }

    fn set_active(&mut self, active: bool, cx: &mut Context<Self>) {
        self.active = active;
        if !active {
            self.task = None;
        } else if matches!(self.state, State::Playing(_)) && self.task.is_none() {
            self.run(cx);
        }
    }

    /// The picture was painted on screen.
    fn on_screen(&mut self, cx: &mut Context<Self>) {
        self.round = Pictures::consent_round(cx);
        match self.state {
            State::Waiting if self.active && self.plays_alone(cx) => {
                self.start(Cause::OnScreen, cx);
            }
            State::Playing(Cause::OnScreen) if !self.plays_alone(cx) => self.rest(cx),
            State::Playing(_) if self.task.is_none() => self.run(cx),
            _ => {}
        }
    }

    pub(super) fn set_hovered(&mut self, on: bool, cx: &mut Context<Self>) {
        self.hovered = on;
        let playing = matches!(self.state, State::Playing(_));
        let again =
            matches!(self.place, Place::Sticker | Place::Picker) && self.state == State::Stopped;
        if on && !playing && (!self.plays_alone(cx) || again) {
            self.start(Cause::Hover, cx);
        } else if !on && !self.plays_alone(cx) && self.state != State::Playing(Cause::Button) {
            self.rest(cx);
        }
        cx.notify();
    }

    /// The play or pause button.
    fn toggle(&mut self, cx: &mut Context<Self>) {
        if matches!(self.state, State::Playing(_)) {
            self.state = State::Stopped;
            self.task = None;
            cx.notify();
        } else {
            self.start(Cause::Button, cx);
        }
    }

    fn start(&mut self, cause: Cause, cx: &mut Context<Self>) {
        self.state = State::Playing(cause);
        self.played = Duration::ZERO;
        self.run(cx);
        cx.notify();
    }

    /// Back to the first frame.
    fn rest(&mut self, cx: &mut Context<Self>) {
        self.state = State::Waiting;
        self.task = None;
        self.show(None, cx);
    }

    fn show(&mut self, frame: Option<Arc<RenderImage>>, cx: &mut Context<Self>) {
        if let Some(old) = std::mem::replace(&mut self.frame, frame) {
            cx.drop_image(old, None);
        }
        self.seen.set(false);
        cx.notify();
    }

    /// Decodes from the first frame on while the window is active. A player
    /// not painted since the consent for other sites was taken back fetches
    /// nothing more from them.
    fn run(&mut self, cx: &mut Context<Self>) {
        let stale = self.key.source.is_external() && self.round != Pictures::consent_round(cx);
        if !self.active || stale {
            return;
        }
        let Some(mut animation) = Pictures::play(&self.key, cx) else {
            return;
        };
        let seen = Rc::clone(&self.seen);
        self.task = Some(cx.spawn(async move |this, cx| {
            let clock = cx.background_executor().clone();
            let mut due = clock.now();
            let mut started = None;
            let (mut asked, mut counted) = (Duration::ZERO, Duration::ZERO);
            while let Some((picture, shown)) = animation.next().await {
                let start = *started.get_or_insert_with(|| clock.now());
                let next = |p: &mut Self, cx: &mut Context<Self>| {
                    p.show(Some(picture.image), cx);
                };
                if this.update(cx, next).is_err() {
                    return;
                }
                let Ok(shown) = this.read_with(cx, |p, _| p.shows_for(shown)) else {
                    return;
                };
                due = (due + shown).max(clock.now());
                clock.timer(due - clock.now()).await;
                let mut looks = 0;
                while !seen.get() {
                    if looks == LOOKS {
                        this.update(cx, Self::rest).ok();
                        return;
                    }
                    looks += 1;
                    clock.timer(LOOK_EVERY).await;
                }
                // The time that passed, which is longer than the frames ask
                // for when they decode slowly.
                asked += shown;
                let total = asked.max(clock.now() - start);
                let spent = total - counted;
                counted = total;
                if !matches!(this.update(cx, |p, cx| p.go_on(spent, cx)), Ok(true)) {
                    return;
                }
            }
            this.update(cx, |p, cx| {
                p.state = State::Stopped;
                cx.notify();
            })
            .ok();
        }));
    }

    /// How long a frame of `shown` stays: no longer than there is left to
    /// play, so a slow animation does not keep its place from another.
    fn shows_for(&self, shown: Duration) -> Duration {
        if self.place == Place::Viewer {
            shown
        } else {
            shown.min(PLAYS_FOR.saturating_sub(self.played))
        }
    }

    /// Counts the time a frame took; `false` once the time is up.
    fn go_on(&mut self, spent: Duration, cx: &mut Context<Self>) -> bool {
        self.played += spent;
        if self.place == Place::Viewer || self.played < PLAYS_FOR {
            return true;
        }
        self.state = State::Stopped;
        cx.notify();
        false
    }
}

/// What lies over an animation: a layer that notices whether it is on
/// screen, the GIF mark, and the play button (in the middle while it stands
/// still) or, under the pointer, the pause button. `name` begins their
/// selectors.
pub(super) fn overlay(player: &Entity<GifPlayer>, name: &str, cx: &App) -> Vec<AnyElement> {
    let t = *Theme::of(cx);
    let c = t.colors;
    let p = player.read(cx);
    let (seen, waiting) = (Rc::clone(&p.seen), player.downgrade());
    let mut out = vec![
        canvas(
            |_, _, _| {},
            move |bounds, (), window, cx| {
                let shown = window.content_mask().bounds.intersect(&bounds);
                if shown.size.width <= px(0.) || shown.size.height <= px(0.) {
                    return;
                }
                seen.set(true);
                cx.defer(move |cx| {
                    waiting.update(cx, GifPlayer::on_screen).ok();
                });
            },
        )
        .absolute()
        .inset_0()
        .size_full()
        .into_any_element(),
    ];
    let watched = p.place == Place::Viewer && matches!(p.state, State::Playing(_));
    if watched || p.place == Place::Picker {
        return out;
    }
    if p.place == Place::Message {
        let moving = p.active && matches!(p.state, State::Playing(_));
        let mark = format!("{name}-{}", if moving { "moving" } else { "still" });
        out.push(
            div()
                .debug_selector(move || mark)
                .absolute()
                .top(px(8.))
                .left(px(8.))
                .px(px(5.))
                .py(px(1.))
                .rounded(t.radius.sm)
                .bg(c.bg_overlay)
                .text_color(c.text_normal)
                .text_size(t.text.xs)
                .font_weight(FontWeight::BOLD)
                .child(Text::new(Key::GifMark).resolve())
                .into_any_element(),
        );
    }
    let playing = match p.state {
        State::Playing(Cause::Hover) => return out,
        State::Playing(_) if !p.hovered => return out,
        State::Playing(_) => true,
        State::Waiting | State::Stopped => false,
    };
    // Drawn before it is on screen and about to play: no button flashes up.
    if p.state == State::Waiting && p.plays_alone(cx) {
        return out;
    }
    let (side, glyph, label) = if playing {
        (px(32.), IconName::Pause, Key::GifPause)
    } else {
        (px(44.), IconName::Play, Key::GifPlay)
    };
    let selector = format!("{name}-{}", if playing { "pause" } else { "play" });
    let toggled = player.clone();
    let button = div()
        .id(ElementId::Name(selector.clone().into()))
        .debug_selector(move || selector)
        .size(side)
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .bg(c.bg_overlay)
        .text_color(c.text_normal)
        .cursor_pointer()
        .hover(|s| s.bg(c.bg_active))
        .tooltip(tooltip(Text::new(label).resolve()))
        .on_mouse_down(MouseButton::Left, |_, window, cx| {
            window.prevent_default();
            cx.stop_propagation();
        })
        .on_click(move |_, _, cx| {
            cx.stop_propagation();
            toggled.update(cx, GifPlayer::toggle);
        })
        .child(icon(glyph).size(side * 0.5));
    out.push(
        div()
            .absolute()
            .inset_0()
            .flex()
            .map(|d| {
                if playing {
                    d.items_end().justify_start().p(px(8.))
                } else {
                    d.items_center().justify_center()
                }
            })
            .child(button)
            .into_any_element(),
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{AppContext as _, TestAppContext};
    use owncord_bridge::{RuntimeSlot, Tokio};
    use owncord_client::images::{
        BoxFuture, ExternalFailure, Fit, ImageSource, MediaFetch, MediaReply, TransportError,
    };
    use owncord_client::types::SessionId;

    struct Silent;

    impl MediaFetch for Silent {
        fn fetch(
            &self,
            session: SessionId,
            _: String,
            _: u64,
        ) -> BoxFuture<'_, Result<MediaReply, TransportError>> {
            assert_eq!(session, SessionId::new(1).unwrap());
            Box::pin(std::future::pending())
        }

        fn external(
            &self,
            session: SessionId,
            _: Arc<str>,
        ) -> BoxFuture<'_, Result<Arc<Vec<u8>>, ExternalFailure>> {
            assert_eq!(session, SessionId::new(1).unwrap());
            Box::pin(std::future::pending())
        }
    }

    /// Edge case: the consent for other sites is taken back while the window
    /// is not active. The window active again asks for nothing more until the
    /// picture is painted once more, which takes a new consent.
    #[gpui::test]
    fn a_gif_from_another_site_asks_for_nothing_once_the_consent_is_gone(cx: &mut TestAppContext) {
        cx.executor().allow_parking();
        cx.update(|cx| {
            Tokio::init(cx, RuntimeSlot::build().unwrap());
            owncord_services::init_pictures(Arc::new(Silent), cx);
        });
        let key = ImageKey {
            session: SessionId::new(1).unwrap(),
            source: ImageSource::External("https://i.example.net/cat.gif".into()),
            fit: Fit {
                width: 64,
                height: 48,
            },
        };
        let vcx = cx.add_empty_window();
        let player =
            vcx.update(|window, cx| cx.new(|cx| GifPlayer::new(key, Place::Message, window, cx)));
        player.update(vcx, |p, cx| {
            p.set_active(true, cx);
            p.on_screen(cx);
            assert!(p.task.is_some());
            p.set_active(false, cx);
            Pictures::forget_external(cx);
            p.set_active(true, cx);
            assert!(p.task.is_none());
            p.on_screen(cx);
            assert!(p.task.is_some());
        });
    }
}
