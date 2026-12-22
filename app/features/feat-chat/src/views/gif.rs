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

use crate::Pictures;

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

/// Whether animations play without the pointer on them.
fn plays_alone(cx: &App) -> bool {
    !cx.reduce_motion() && cx.try_global::<AnimateGifs>().is_none_or(|a| a.0)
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
            task: None,
            _subscriptions: [activation, release],
        }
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
        match self.state {
            State::Waiting if self.active && plays_alone(cx) => {
                self.start(Cause::OnScreen, cx);
            }
            State::Playing(Cause::OnScreen) if !plays_alone(cx) => self.rest(cx),
            _ => {}
        }
    }

    pub(super) fn set_hovered(&mut self, on: bool, cx: &mut Context<Self>) {
        self.hovered = on;
        let playing = matches!(self.state, State::Playing(_));
        let again = self.place == Place::Sticker && self.state == State::Stopped;
        if on && !playing && (!plays_alone(cx) || again) {
            self.start(Cause::Hover, cx);
        } else if !on && !plays_alone(cx) && self.state != State::Playing(Cause::Button) {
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

    fn run(&mut self, cx: &mut Context<Self>) {
        let Some(mut animation) = Pictures::play(&self.key, cx) else {
            return;
        };
        let seen = Rc::clone(&self.seen);
        self.task = Some(cx.spawn(async move |this, cx| {
            let clock = cx.background_executor().clone();
            let mut due = clock.now();
            while let Some((picture, shown)) = animation.next().await {
                let next = |p: &mut Self, cx: &mut Context<Self>| {
                    p.show(Some(picture.image), cx);
                };
                if this.update(cx, next).is_err() {
                    return;
                }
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
                if !matches!(this.update(cx, |p, cx| p.go_on(shown, cx)), Ok(true)) {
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

    /// Counts a frame that showed for `shown`; `false` once the time is up.
    fn go_on(&mut self, shown: Duration, cx: &mut Context<Self>) -> bool {
        self.played += shown;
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
    if p.place == Place::Viewer {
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
                .right(px(8.))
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
    if p.state == State::Waiting && plays_alone(cx) {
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
