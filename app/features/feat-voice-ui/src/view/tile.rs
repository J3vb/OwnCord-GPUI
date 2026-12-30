//! One tile of the call view (UI-222): the picture, whose it is, and its
//! buttons while the pointer is on it. It looks and works like that of
//! J3vb/OwnCord (AGPL-3.0) `Client/src/features/voice/videoGrid/`.

use gpui::{
    AnyElement, App, BoxShadow, ClickEvent, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, SharedString, StatefulInteractiveElement as _, Styled as _, black,
    div, prelude::FluentBuilder as _, px,
};
use owncord_client::types::{VideoKind, VideoSource, VideoState};
use owncord_services::{Spot, avatar_picture};
use owncord_ui::Avatar;
use owncord_ui::kit::context_menu;
use owncord_ui::{Button, ButtonKind, Key, Text, Theme, UserText};
use owncord_viewmodel::{CallPerson, TileKey};

use super::call_view::CallView;
use super::people::PersonPlace;
use super::plate::{STAGE_PLATE, cam_mark, name_plate, sound_badge, tile_line};
use super::surface::Surface;
use super::tile_menu::menu_of;
use super::watching::ended_cover;
use crate::share::waits_for;

/// A tile lower than this is a low one.
const LOW: f32 = 112.;
/// One narrower than this, in the row, is a narrow one.
const NARROW: f32 = 160.;

/// How far over the foot of the stage its volume and badge are: above the bar
/// with the name.
const FOOT_ON_STAGE: f32 = STAGE_PLATE + 8.;

/// A button in the middle of a tile without a picture.
fn wide(id: impl Into<gpui::ElementId>, label: Key, cx: &App) -> Button {
    let ground = Theme::of(cx).colors.bg_active;
    Button::new(id, ButtonKind::Secondary, Text::new(label)).boxed(32., ground, cx)
}

/// The line around somebody who speaks.
pub(super) fn ring(color: gpui::Hsla) -> Vec<BoxShadow> {
    vec![BoxShadow {
        color,
        offset: gpui::point(px(0.), px(0.)),
        blur_radius: px(0.),
        spread_radius: px(2.),
        inset: false,
    }]
}

/// A tile's id for elements and tests: "camera-3", "screen-3", "person-3".
pub(crate) fn tile_id(key: TileKey) -> SharedString {
    let (what, user) = match key {
        TileKey::Video(v) if v.kind == VideoKind::Screen => ("screen", v.user),
        TileKey::Video(v) => ("camera", v.user),
        TileKey::Music(user) => ("music", user),
        TileKey::Person(user) => ("person", user),
    };
    format!("{what}-{}", user.get()).into()
}

/// What a camera's tile says without words: that its person is not heard, and
/// that it is a camera, until the size buttons take that place.
fn camera_marks(
    person: Option<&CallPerson>,
    seat: Seat,
    pointed: bool,
    cx: &App,
) -> Vec<AnyElement> {
    let foot = if seat == Seat::Stage {
        FOOT_ON_STAGE
    } else {
        8.
    };
    let badge = sound_badge(person, foot, cx).map(IntoElement::into_any_element);
    let mark = !(pointed || seat == Seat::Full);
    let mark = mark.then(|| cam_mark(cx).into_any_element());
    badge.into_iter().chain(mark).collect()
}

/// Where a tile stands in the view. It decides what the tile says over its
/// picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Seat {
    /// One of the grid.
    Grid,
    /// In the row below the stage.
    Row,
    /// On the stage, over the others.
    Stage,
    /// Over the whole screen.
    Full,
}

/// The room a tile has.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Room {
    pub(crate) seat: Seat,
    pub(crate) width: f32,
    pub(crate) height: f32,
}

impl Room {
    /// It has room for one button and no words.
    fn low(self) -> bool {
        self.height < LOW
    }

    /// Its buttons are no more than "...".
    pub(super) fn narrow(self) -> bool {
        self.seat == Seat::Row && self.width < NARROW
    }
}

impl CallView {
    /// The tile `key`, filling its parent, which gives it `room`; `bar` is
    /// over the picture.
    pub(crate) fn tile(
        &self,
        key: TileKey,
        room: Room,
        bar: Option<AnyElement>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let low = room.low();
        let source = match key {
            TileKey::Video(source) => source,
            TileKey::Music(user) => return self.music_tile(user, low, cx),
            TileKey::Person(user) => {
                return self.person_card(user, PersonPlace::Tile(room.width), &self.tiles, cx);
            }
        };
        let c = Theme::of(cx).colors;
        let grid = self.grid(cx);
        let person = (grid.person(source.user).or(grid.ended(source))).cloned();
        let camera = source.kind == VideoKind::Camera;
        let speaking = camera && person.as_ref().is_some_and(|p| p.speaking);
        let shows = grid.plays(source) && !grid.popped(source);
        let full = room.seat == Seat::Full;
        let id = tile_id(key);
        let selector = id.clone();
        let content: AnyElement = match self.surface(source) {
            Some(surface) => self.picture(surface, source, person.as_ref(), !low, cx),
            None if grid.popped(source) => self.popped(source, low, cx),
            None => self.poster(source, cx),
        };
        let over = self.over_picture(source, person.as_ref(), room, cx);
        let me = cx.entity().downgrade();
        let focus = self.tiles.row(id.clone(), cx);
        // Tab stays on what is over the whole screen.
        let focus = if full { focus.home(&self.layer) } else { focus };
        let tile = focus
            .framed(div().id(id))
            .debug_selector(move || format!("tile-{selector}"))
            .size_full()
            .rounded(self.corners(source, cx))
            .overflow_hidden()
            .bg(if shows { black() } else { c.bg_secondary })
            .when(speaking && !full, |d| d.shadow(ring(c.text_positive)))
            .when(!full, |d| {
                d.focus_visible(move |s| s.border(px(3.)).border_color(c.focus_ring))
            })
            .on_mouse_move(cx.listener(move |this, _, _, cx| this.pointer_moved(key, cx)))
            .on_hover(cx.listener(move |this, on: &bool, window, cx| {
                // A key ends a hover too, and Tab over the whole screen has
                // just brought the buttons.
                if !*on && !(full && window.last_input_was_keyboard()) {
                    this.pointer_left(key, cx);
                }
            }))
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, ev: &gpui::MouseDownEvent, _, _| {
                    this.twice = ev.click_count == 2
                }),
            )
            .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                if this.surface(source).is_some_and(|s| s.read(cx).dragged()) {
                    return;
                }
                this.click_tile(source, ev.click_count(), window, cx);
            }))
            .child(content)
            .children(over)
            .children(bar);
        context_menu(tile, move |cx| menu_of(&me, source, cx)).into_any_element()
    }

    /// How round the corners of the tile of `source` are: a shared screen
    /// that is large keeps its own.
    pub(super) fn corners(&self, source: VideoSource, cx: &App) -> Pixels {
        let large = self.full_screen() == Some(source)
            || (source.kind == VideoKind::Screen && self.grid(cx).stage() == Some(source));
        if large {
            px(0.)
        } else {
            Theme::of(cx).radius.sm
        }
    }

    /// What lies over the picture of `source`: whose it is, who watches, how
    /// loud it is and the buttons. A screen somebody else shares is free of
    /// it until the pointer moves on it.
    fn over_picture(
        &self,
        source: VideoSource,
        person: Option<&CallPerson>,
        room: Room,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let (seat, low) = (room.seat, room.low());
        let grid = self.grid(cx);
        let (ended, popped) = (grid.ended(source).is_some(), grid.popped(source));
        let (own, staged) = (grid.own(source), seat == Seat::Stage);
        let screen = source.kind == VideoKind::Screen;
        let info = (self.surface(source)).is_some_and(|s| s.read(cx).info_open(cx));
        let pointed = (info || self.controls_shown(TileKey::Video(source))) && !ended;
        let clears = screen && !own && grid.plays(source) && !popped;
        let says = pointed || ended || !(clears || seat == Seat::Full);
        let tools = pointed || (staged && says && !ended);
        let mut over = if says {
            self.words_over(source, person, seat, cx)
        } else {
            Vec::new()
        };
        if !screen && !ended {
            over.extend(camera_marks(person, seat, pointed, cx));
        }
        if pointed {
            over.extend(self.arrange_over(source, room, cx));
        }
        if tools {
            over.push(self.tools_over(source, room, cx));
        }
        if pointed && !low {
            let foot = if staged { FOOT_ON_STAGE } else { 6. };
            over.extend(self.stream_volume(source, foot, cx));
        }
        over
    }

    /// The buttons that give the tile another place, where it can have one.
    fn arrange_over(
        &self,
        source: VideoSource,
        room: Room,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if room.seat == Seat::Full || room.low() || self.grid(cx).popped(source) {
            return None;
        }
        let at = div().absolute().top(px(6.)).left(px(6.));
        let buttons = self.arrange_buttons(source, cx);
        Some(at.child(buttons).into_any_element())
    }

    /// The buttons in the corner, below the badge that says who watches.
    fn tools_over(&self, source: VideoSource, room: Room, cx: &mut Context<Self>) -> AnyElement {
        let staged = room.seat == Seat::Stage;
        let beside = self.viewers(source, cx).is_some() && !staged;
        let (top, right) = match (staged, beside) {
            (true, _) => (8., 8.),
            (_, true) => (40., 6.),
            _ => (6., 6.),
        };
        div()
            .absolute()
            .top(px(top))
            .right(px(right))
            .child(self.tile_buttons(source, room, cx))
            .into_any_element()
    }

    /// Whose video it is with what they play and how well it comes in, and who
    /// watches.
    fn words_over(
        &self,
        source: VideoSource,
        person: Option<&CallPerson>,
        seat: Seat,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let ended = self.grid(cx).ended(source).is_some();
        let (staged, screen) = (seat == Seat::Stage, source.kind == VideoKind::Screen);
        let game = person.and_then(|p| p.game.clone()).filter(|_| staged);
        let viewers = self.viewers(source, cx).filter(|_| !ended);
        let quality = matches!(seat, Seat::Stage | Seat::Full)
            .then(|| self.quality(source, cx))
            .flatten();
        let plate = name_plate(person, (screen, screen && !ended), seat, cx)
            // The badge has a place of its own at the end of the stage's bar.
            .when(staged && viewers.is_some(), |d| d.pr(px(72.)))
            .children(game.map(|game| {
                div()
                    .debug_selector(|| "tile-game".into())
                    .min_w_0()
                    .truncate()
                    .text_size(Theme::of(cx).text.xs)
                    .font_weight(gpui::FontWeight::NORMAL)
                    .child(UserText::new(game.to_string()).0)
            }))
            .children(quality.map(|q| {
                div()
                    .flex_none()
                    .when(staged, gpui::Styled::ml_auto)
                    .child(q)
            }));
        let viewers = viewers.map(|v| {
            let (right, v) = if staged {
                (10., v.absolute().bottom(px(5.)))
            } else {
                (6., v.absolute().top(px(6.)))
            };
            v.right(px(right)).into_any_element()
        });
        std::iter::once(plate.into_any_element())
            .chain(viewers)
            .collect()
    }

    /// The video that plays, or why there is no picture.
    fn picture(
        &self,
        surface: &Entity<Surface>,
        source: VideoSource,
        person: Option<&CallPerson>,
        roomy: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let grid = self.grid(cx);
        let s = surface.read(cx);
        let own_screen = source.kind == VideoKind::Screen && grid.own(source);
        let line = match s.state() {
            VideoState::Refused => Some(Text::new(Key::CallRefused).resolve()),
            _ if own_screen => {
                let state = self.models.read(cx).voice.read(cx).screen();
                let waits = waits_for(state, s.has_picture());
                waits.map(|key| Text::new(key).resolve())
            }
            _ if s.has_picture() => None,
            _ if grid.own(source) => Some(Text::new(Key::CallCameraStarting).resolve()),
            _ => Some(SharedString::default()),
        };
        let keyed = self.keyed(TileKey::Video(source));
        let own = (own_screen && roomy && line.is_none())
            .then(|| self.own_share(source, keyed, cx))
            .flatten();
        div()
            .size_full()
            .child(surface.clone())
            .children(own)
            .children(line.map(|l| {
                if l.is_empty() {
                    self.face(person, 48., cx).into_any_element()
                } else {
                    tile_line(l, cx).into_any_element()
                }
            }))
            .children(ended_cover(grid, source, cx))
            .into_any_element()
    }

    pub(super) fn avatar(&self, person: Option<&CallPerson>, size: f32, cx: &App) -> Avatar {
        let picture = person.and_then(|p| {
            let (session, _) = self.grid(cx).place()?;
            avatar_picture(session, p.avatar.as_ref()?, Spot("tile", p.user.get()))
        });
        let name = person.map(|p| p.name.to_string()).unwrap_or_default();
        Avatar::new(name, px(size)).picture(picture)
    }

    /// The person in the middle of a tile without video.
    fn face(&self, person: Option<&CallPerson>, size: f32, cx: &App) -> impl IntoElement + use<> {
        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .child(self.avatar(person, size, cx))
    }

    /// A video that waits for a click.
    fn poster(&self, source: VideoSource, cx: &mut Context<Self>) -> AnyElement {
        let own_screen = source.kind == VideoKind::Screen && self.grid(cx).own(source);
        let label = if own_screen {
            Key::ShareShowPreview
        } else {
            Key::CallWatch
        };
        let me = cx.entity().downgrade();
        let id = format!("play-{}", tile_id(TileKey::Video(source)));
        let selector = id.clone();
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .child(
                div().debug_selector(move || selector.clone()).child(
                    wide(SharedString::from(id), label, cx)
                        .tab_stop(self.keyed(TileKey::Video(source)))
                        .on_click(move |window, cx| {
                            cx.stop_propagation();
                            me.update(cx, |v, cx| {
                                v.keys_to_tile(source, window, cx);
                                // Also the second click of a double one
                                // that began on another tile.
                                let clicks = if std::mem::take(&mut v.twice) { 2 } else { 1 };
                                v.click_tile(source, clicks, window, cx);
                            })
                            .ok();
                        }),
                ),
            )
            .into_any_element()
    }

    /// A video that plays in a window of its own.
    fn popped(&self, source: VideoSource, low: bool, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::of(cx);
        let me = cx.entity().downgrade();
        div()
            .debug_selector(|| "tile-popped".into())
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(t.space.s2)
            .text_center()
            .text_size(t.text.sm)
            .text_color(t.colors.text_muted)
            .when(!low, |d| d.child(Text::new(Key::CallPoppedOut).resolve()))
            .child(
                div().debug_selector(|| "tile-bring-back".into()).child(
                    wide("tile-bring-back", Key::CallBringBack, cx)
                        .tab_stop(self.keyed(TileKey::Video(source)))
                        .on_click(move |window, cx| {
                            cx.stop_propagation();
                            me.update(cx, |v, cx| {
                                v.keys_to_tile(source, window, cx);
                                v.pop_out(source, false, cx);
                            })
                            .ok();
                        }),
                ),
            )
            .into_any_element()
    }
}
