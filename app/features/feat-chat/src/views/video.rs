//! A video in its message (UI-250): its first picture, and the controls the
//! current client gets from its web view. The clip player plays it
//! ([`owncord_services::clips::video`], D-703). One this client cannot play
//! opens in the system's player ([`elsewhere`]).

mod controls;
mod elsewhere;
mod keys;

use std::time::Duration;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, ClickEvent, Context, Div, ElementId, FocusHandle, InteractiveElement as _,
    IntoElement, MouseButton, ObjectFit, ParentElement as _, Pixels, RenderOnce, SharedString,
    StatefulInteractiveElement as _, Styled as _, StyledImage as _, Task, Window, black, div, img,
    px, relative, white,
};
use owncord_client::types::{Attachment, SessionId};
use owncord_services::clips::{ClipPlace, ClipView, Clips, PosterView, Posters, Rest};
use owncord_services::downloads::{Download, Downloads, failure_text};
use owncord_ui::kit::{IconName, icon, spinner_of};
use owncord_ui::{Key, Text, Theme, over_picture, over_picture_button};
use owncord_viewmodel::files::clip_time;
use owncord_viewmodel::video_box::video_box;

use super::pictures::{Reveal, spoiler_cover};

pub(super) use keys::is_at as keyboard_is_at;

/// How long the controls stay after the pointer moved last.
const STAY: Duration = Duration::from_secs(3);

/// A narrower player has only the play and the full screen button.
const WIDE: f32 = 220.;

/// The card of a video. `cover` reveals one that is a covered spoiler.
pub(super) fn card(
    (session, place): (SessionId, Option<ClipPlace>),
    a: &Attachment,
    at: (usize, usize),
    cover: Option<Reveal>,
    cx: &mut App,
) -> AnyElement {
    let plays = Posters::entity(cx).is_some();
    if let Some(reveal) = cover {
        // Over the border of a poster too.
        let (empty, edge) = if plays {
            (sized(size_of(session, a, cx), cx), px(0.))
        } else {
            (elsewhere::poster_box(cx), px(-1.))
        };
        let cover = div()
            .id(id("spoiler", at))
            .debug_selector(move || selector("spoiler", at))
            .absolute()
            .inset(edge)
            .rounded(Theme::of(cx).radius.md);
        let cover = spoiler_cover(cover, reveal, cx);
        return empty.child(cover).into_any_element();
    }
    let unplayable = matches!(Posters::view(session, &a.id, cx), PosterView::Unplayable);
    if !plays || unplayable && Clips::video(session, &a.id, cx).is_none() {
        return elsewhere::poster(session, a, at, plays, cx);
    }
    VideoPlayer {
        session,
        attachment: a.clone(),
        place,
        at,
        full: false,
        stops: owncord_ui::stops(),
    }
    .into_any_element()
}

fn id(part: &str, (row, ix): (usize, usize)) -> ElementId {
    ElementId::NamedInteger(format!("video-{part}-{ix}").into(), row as u64)
}

fn selector(part: &str, (row, ix): (usize, usize)) -> String {
    format!("video-{part}-{row}-{ix}")
}

/// The size of the pictures of a video, once the client or the server knows.
fn size_of(session: SessionId, a: &Attachment, cx: &App) -> Option<(u32, u32)> {
    Posters::size(session, &a.id, cx).or(a.width.zip(a.height))
}

/// The black box of a video of `size` pixels.
fn sized(size: Option<(u32, u32)>, cx: &App) -> Div {
    let shape = video_box(size);
    shaped(shape.width, shape.ratio)
        .bg(black())
        .rounded(Theme::of(cx).radius.md)
}

/// A box of `width`, narrower in a narrow column, that keeps `ratio`, its
/// width over its height. What is in it lies over it. A padding makes the
/// height: an aspect ratio would measure the row for the full width (G-454).
fn shaped(width: f32, ratio: f32) -> Div {
    div()
        .relative()
        .w(px(width))
        .max_w_full()
        .overflow_hidden()
        .child(div().w_full().pt(relative(1. / ratio)))
}

/// What the pointer does over a player.
struct Pointer {
    /// It moved here a moment ago.
    here: bool,
    /// It is over the volume.
    on_volume: bool,
    /// Of the controls. A press on the player gives it to all of them, for
    /// the keys; Tab gives it to one, and then they show.
    focus: FocusHandle,
    _leave: Task<()>,
}

impl Pointer {
    fn new(cx: &mut Context<Self>) -> Self {
        Self {
            here: false,
            on_volume: false,
            focus: cx.focus_handle(),
            _leave: Task::ready(()),
        }
    }

    fn moved(&mut self, cx: &mut Context<Self>) {
        let timer = cx.background_executor().timer(STAY);
        self._leave = cx.spawn(async move |this, cx| {
            timer.await;
            this.update(cx, Self::left).ok();
        });
        if !std::mem::replace(&mut self.here, true) {
            cx.notify();
        }
    }

    fn left(&mut self, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.here, false) {
            cx.notify();
        }
    }
}

/// A video with its controls, in its message or over the whole window.
#[derive(IntoElement)]
pub(super) struct VideoPlayer {
    session: SessionId,
    attachment: Attachment,
    place: Option<ClipPlace>,
    /// The row it is in, and which of its files it is.
    at: (usize, usize),
    /// It fills the window.
    full: bool,
    /// Whether Tab stops at its buttons: it is drawn later than it is made.
    stops: bool,
}

/// How a video plays now.
struct Now {
    playing: bool,
    /// It loads, or waits for more of its file.
    waits: bool,
    failed: bool,
    /// It can jump.
    active: bool,
    fraction: f32,
    time: SharedString,
}

impl VideoPlayer {
    /// The video over the whole window.
    pub(super) fn full(session: SessionId, attachment: Attachment) -> Self {
        Self {
            session,
            attachment,
            place: None,
            at: (0, 0),
            full: true,
            stops: true,
        }
    }

    /// The element id of a part: its row can move while it has the keyboard.
    fn key(&self, part: &str) -> SharedString {
        let full = if self.full { "full-" } else { "" };
        format!("video-{full}{part}-{}", self.attachment.id).into()
    }

    fn part(&self, part: &str) -> String {
        let part = if self.full {
            format!("full-{part}")
        } else {
            part.to_owned()
        };
        selector(&part, self.at)
    }

    fn now(&self, look: &PosterView, waits: bool, cx: &App) -> Now {
        let length = match look {
            PosterView::Ready(still) => still.length,
            _ => None,
        };
        let state = Clips::state(self.session, &self.attachment.id, cx);
        let loads = matches!(state, ClipView::Loading(_));
        let active = matches!(state, ClipView::Active { .. });
        let (playing, fraction, time) = match &state {
            ClipView::Active { head, length } | ClipView::Loading(Some(Rest { head, length })) => (
                head.is_playing(),
                head.fraction(),
                format!("{} / {}", clip_time(head.position()), clip_time(*length)).into(),
            ),
            _ => (
                false,
                0.,
                length.map_or("0:00".into(), |length| {
                    format!("0:00 / {}", clip_time(length)).into()
                }),
            ),
        };
        Now {
            playing: playing || loads,
            waits: waits || loads || !active && matches!(look, PosterView::Loading),
            failed: matches!(state, ClipView::Failed),
            active,
            fraction,
            time,
        }
    }

    /// Its pictures as it plays; the first one until they are there.
    fn pictures(&self, look: &PosterView, corners: Pixels, cx: &mut App) -> Div {
        let view = Clips::video(self.session, &self.attachment.id, cx);
        let screen = view.filter(|v| v.full == self.full).map(|v| v.screen);
        let plays = (screen.as_ref()).is_some_and(|screen| screen.read(cx).has_picture());
        let still = match look {
            PosterView::Ready(still) if !plays => Some(img(still.image.clone())),
            _ => None,
        };
        // The screen is drawn without a picture too: that is how it knows
        // that it is seen, and how large its first one is to be.
        if let Some(screen) = &screen {
            screen.update(cx, |s, _| s.set_corners(corners));
        }
        let still = still.map(|still| {
            let still = still.object_fit(ObjectFit::Contain);
            over(still.size_full().rounded(corners))
        });
        div()
            .absolute()
            .inset_0()
            .children(still)
            .children(screen.map(over))
    }

    /// Saves it: shows while the pointer is over the player; over the whole
    /// screen, where it always is, with the controls.
    fn save(&self, group: SharedString, shows: bool, cx: &mut App) -> Div {
        let (session, a) = (self.session, self.attachment.clone());
        let name = self.part("save");
        div()
            .absolute()
            .top(px(8.))
            .right(px(8.))
            .map(|d| match self.full {
                true => d.opacity(if shows { 1. } else { 0. }),
                false => (d.opacity(0.)).group_hover(group, |s| s.opacity(1.)),
            })
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                over_picture_button(div().id(self.key("save")), cx)
                    .debug_selector(move || name)
                    .size(px(32.))
                    .rounded(Theme::of(cx).radius.sm)
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .tooltip(owncord_ui::kit::tooltip(Text::new(Key::Download).resolve()))
                    .on_click(move |_, _, cx| Downloads::save(session, &a, cx))
                    .child(icon(IconName::Download).size(px(16.))),
            )
    }

    /// What went wrong, or how far saving it is.
    fn note(&self, now: &Now, cx: &App) -> Option<Div> {
        let text = match Downloads::state(self.session, &self.attachment.id, cx) {
            Some(d @ Download::Running { .. }) => Text::new(Key::Downloading)
                .arg("percent", d.percent().unwrap_or(0).to_string())
                .resolve(),
            Some(Download::Failed(why)) => failure_text(why).resolve(),
            None if now.failed => Text::new(Key::VideoFailed).resolve(),
            None => return None,
        };
        let t = *Theme::of(cx);
        let name = self.part("note");
        let note = over_picture(div(), cx)
            .debug_selector(move || name)
            .absolute()
            .top(px(8.))
            .left(px(8.))
            .px(px(6.))
            .py(px(2.))
            .rounded(t.radius.sm)
            .text_size(t.text.xs);
        Some(note.child(text))
    }
}

/// `child` over its whole parent.
fn over(child: impl IntoElement) -> Div {
    div().absolute().inset_0().child(child)
}

/// What fills its parent, with `child` in the middle.
fn middle(child: impl IntoElement) -> Div {
    over(child).flex().items_center().justify_center()
}

impl RenderOnce for VideoPlayer {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        owncord_ui::with_stops(self.stops, || self.draw(window, cx))
    }
}

impl VideoPlayer {
    fn draw(&self, window: &mut Window, cx: &mut App) -> impl IntoElement + use<> {
        let full = self.full;
        let name = self.key("pointer");
        let held = window.use_keyed_state(name, cx, |window, cx| {
            let new = Pointer::new(cx);
            if full {
                window.focus(&new.focus, cx);
            }
            new
        });
        let look = Posters::view(self.session, &self.attachment.id, cx);
        let size = size_of(self.session, &self.attachment, cx);
        let view = Clips::video(self.session, &self.attachment.id, cx);
        let now = self.now(&look, view.is_some_and(|v| v.waits), cx);
        let wide = self.full || video_box(size).width >= WIDE;
        let corners = if self.full {
            px(0.)
        } else {
            Theme::of(cx).radius.md
        };
        let name = self.part("player");
        let group = self.key("player");
        let empty = if self.full {
            div().relative().size_full().bg(black())
        } else {
            sized(size, cx)
        };
        let focus = held.read(cx).focus.clone();
        let tabbed = focus.contains_focused(window, cx) && !focus.is_focused(window);
        let shows = !now.playing || tabbed || held.read(cx).here || held.read(cx).on_volume;
        let (moved, left) = (held.clone(), held.clone());
        let (session, place) = (self.session, self.place);
        let pressed = self.attachment.clone();
        let (on_press, on_key) = (focus.clone(), self.on_key(&focus));
        empty
            .id(group.clone())
            .debug_selector(move || name)
            .group(group.clone())
            .key_context(keys::CONTEXT)
            .on_key_down(on_key)
            .capture_any_mouse_down(move |_, window, cx| window.focus(&on_press, cx))
            .on_mouse_move(move |_, _, cx| moved.update(cx, Pointer::moved))
            .on_hover(move |on, _, cx| {
                if !on {
                    left.update(cx, Pointer::left);
                }
            })
            .child(self.pictures(&look, corners, cx))
            .child(
                div()
                    .id(self.key("press"))
                    .absolute()
                    .inset_0()
                    // A press selects no text.
                    .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                    .on_click(move |e: &ClickEvent, _, cx| {
                        Clips::toggle(session, &pressed, place, cx);
                        if e.click_count() == 2 {
                            if full {
                                Clips::leave_full_screen(cx);
                            } else {
                                Clips::fill_screen(session, &pressed, place, cx);
                            }
                        }
                    }),
            )
            .when(now.waits, |d| {
                d.child(middle(spinner_of(px(48.))).text_color(white()))
            })
            .child(
                self.controls(&now, wide, &held, cx)
                    .track_focus(&focus)
                    .when(!shows, |d| d.opacity(0.)),
            )
            .children(self.note(&now, cx))
            .child(self.save(group, shows, cx))
    }
}
