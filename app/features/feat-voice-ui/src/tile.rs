//! One tile of the call view (UI-70): the picture, whose it is, and its
//! buttons while the pointer is on it.

use gpui::{
    AnyElement, App, Bounds, ClickEvent, Context, Entity, InteractiveElement as _, IntoElement,
    MouseButton, ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    WeakEntity, Window, black, div, prelude::FluentBuilder as _, px,
};
use owncord_client::settings::registry;
use owncord_client::types::{UserId, VideoKind, VideoSource, VideoState};
use owncord_services::{Person, Spot, avatar_picture, open_profile, opens_profile, person_menu};
use owncord_ui::Avatar;
use owncord_ui::components::live_badge;
use owncord_ui::kit::{IconName, context_menu, icon};
use owncord_ui::{Button, Key, MenuItem, MenuSide, RowFocus, Text, Theme, UserText, opens_person};
use owncord_viewmodel::{CallPerson, PackRect, TileKey, TileSize};

use crate::call_view::CallView;
use crate::set_choice;
use crate::share::waits_for;
use crate::surface::Surface;
use crate::watching::ended_cover;

/// The width of a card in the strip, and its height.
const CARD: (f32, f32) = (132., 80.);
/// The same where nobody shows video.
const BIG_CARD: (f32, f32) = (224., 150.);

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

/// The person's name as a tile shows it.
pub(crate) fn shown_name(person: Option<&CallPerson>) -> SharedString {
    match person {
        Some(p) if p.me => Text::new(Key::CallYou).resolve(),
        Some(p) if !p.name.is_empty() => UserText::new(p.name.to_string()).0,
        _ => Text::new(Key::VoiceUnknownMember).resolve(),
    }
}

/// The name in a tile's corner, with LIVE on a shared screen and the
/// crossed-out microphone on a person.
fn name_plate(
    person: Option<&CallPerson>,
    (screen, live): (bool, bool),
    cx: &App,
) -> impl IntoElement + use<> {
    let (muted, deafened) = person.map_or((false, false), |p| (p.muted, p.deafened));
    let glyph = match (screen, deafened, muted) {
        (true, ..) | (_, false, false) => None,
        (_, true, _) => Some(IconName::HeadphoneOff),
        (_, _, true) => Some(IconName::MicOff),
    };
    plate(shown_name(person), cx)
        .left(px(6.))
        .bottom(px(6.))
        .when(live, |d| d.child(live_badge(cx)))
        .when_some(glyph, |d, glyph| {
            d.child(div().flex_none().child(icon(glyph).size(px(13.))))
        })
}

/// A name on a dark square over a picture.
fn plate(name: SharedString, cx: &App) -> gpui::Div {
    let t = Theme::of(cx);
    div()
        .absolute()
        .max_w(gpui::relative(0.9))
        .h(px(22.))
        .px(px(7.))
        .flex()
        .items_center()
        .gap(px(6.))
        .rounded(t.radius.sm)
        .bg(black().opacity(0.72))
        .text_size(t.text.sm)
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(gpui::white())
        .child(div().min_w_0().truncate().child(name))
}

/// The same for who shares a screen, while it is `live`.
pub(crate) fn screen_plate(name: SharedString, live: bool, cx: &App) -> gpui::Div {
    plate(name, cx).when(live, |d| d.child(live_badge(cx)))
}

/// The words over a tile without a picture.
pub(crate) fn tile_line(text: SharedString, cx: &App) -> gpui::Div {
    let t = Theme::of(cx);
    div()
        .absolute()
        .inset_0()
        .p(t.space.s4)
        .flex()
        .items_center()
        .justify_center()
        .text_center()
        .text_size(t.text.sm)
        .text_color(t.colors.text_muted)
        .child(text)
}

impl CallView {
    /// The tile `key`, filling its parent; a `low` one has little room.
    pub(crate) fn tile(&self, key: TileKey, low: bool, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let source = match key {
            TileKey::Video(source) => source,
            TileKey::Music(user) => return self.music_tile(user, low, cx),
            TileKey::Person(user) => {
                return self.person_card(user, 36., None, &self.tiles, cx);
            }
        };
        let grid = self.grid(cx);
        let ended = grid.ended(source);
        let person = grid.person(source.user).or(ended).cloned();
        let screen = source.kind == VideoKind::Screen;
        let ended = ended.is_some();
        let live = screen && !ended;
        let speaking = !screen && person.as_ref().is_some_and(|p| p.speaking);
        let full = self.full_screen() == Some(source);
        let id = tile_id(key);
        let selector = id.clone();
        let content: AnyElement = match self.surface(source) {
            Some(surface) => self.picture(surface, source, person.as_ref(), cx),
            None if grid.popped(source) => self.popped(source, low, cx),
            None => self.poster(source, person.as_ref(), low, cx),
        };
        let info = (self.surface(source)).is_some_and(|s| s.read(cx).info_open(cx));
        let shown = (info || self.controls_shown(key)) && !ended;
        let controls = shown.then(|| {
            div()
                .absolute()
                .top(px(6.))
                .left(px(6.))
                .right(px(6.))
                .flex()
                .items_start()
                // In a narrow tile the first ones are cut off.
                .justify_end()
                .gap(px(4.))
                .child(if low {
                    div().flex_1()
                } else {
                    self.chips(source, cx)
                })
                .child(self.tile_buttons(source, cx))
        });
        let volume = (shown && !low).then(|| self.stream_volume(source, cx));
        let me = cx.entity().downgrade();
        let focus = self.tiles.row(id.clone(), cx);
        // Tab stays on what is over the whole screen.
        let focus = if full { focus.home(&self.layer) } else { focus };
        let tile = focus
            .framed(div().id(id))
            .debug_selector(move || format!("tile-{selector}"))
            .size_full()
            .rounded(if full { px(0.) } else { t.radius.md })
            .overflow_hidden()
            .bg(if full { black() } else { c.bg_tertiary })
            .when(!full, |d| {
                d.border_2()
                    .border_color(if speaking {
                        c.green
                    } else {
                        gpui::transparent_black()
                    })
                    .focus_visible(move |s| s.border_color(c.focus_ring))
            })
            .on_mouse_move(cx.listener(move |this, _, _, cx| this.pointer_moved(key, cx)))
            .on_hover(cx.listener(move |this, on: &bool, window, cx| {
                // A key ends a hover too, and Tab over the whole screen has
                // just brought the buttons.
                if !*on && !(full && window.last_input_was_keyboard()) {
                    this.pointer_left(key, cx);
                }
            }))
            .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                if this.surface(source).is_some_and(|s| s.read(cx).dragged()) {
                    return;
                }
                this.click_tile(source, ev.click_count(), window, cx);
            }))
            .child(content)
            // Over the whole screen the name goes with the buttons.
            .when(!full || self.controls_shown(key), |d| {
                d.child(name_plate(person.as_ref(), (screen, live), cx))
            })
            .children(controls)
            .children(volume.flatten());
        context_menu(tile, move |cx| menu_of(&me, source, cx)).into_any_element()
    }

    /// The video that plays, or why there is no picture.
    fn picture(
        &self,
        surface: &Entity<Surface>,
        source: VideoSource,
        person: Option<&CallPerson>,
        cx: &App,
    ) -> AnyElement {
        let grid = self.grid(cx);
        let s = surface.read(cx);
        let line = match s.state() {
            VideoState::Refused => Some(Text::new(Key::CallRefused).resolve()),
            _ if source.kind == VideoKind::Screen && grid.own(source) => {
                let state = self.models.read(cx).voice.read(cx).screen();
                let waits = waits_for(state, s.has_picture());
                waits.map(|key| Text::new(key).resolve())
            }
            _ if s.has_picture() => None,
            _ if grid.own(source) => Some(Text::new(Key::CallCameraStarting).resolve()),
            _ => Some(SharedString::default()),
        };
        div()
            .size_full()
            .child(surface.clone())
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

    fn avatar(&self, person: Option<&CallPerson>, size: f32, cx: &App) -> Avatar {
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
    fn poster(
        &self,
        source: VideoSource,
        person: Option<&CallPerson>,
        low: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = *Theme::of(cx);
        let avatar = (!low).then(|| self.avatar(person, 40., cx));
        let (label, glyph) = match source.kind {
            VideoKind::Screen => (Key::CallWatch, IconName::Monitor),
            _ => (Key::CallShowCamera, IconName::Video),
        };
        let me = cx.entity().downgrade();
        let id = format!("play-{}", tile_id(TileKey::Video(source)));
        let selector = id.clone();
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(t.space.s2)
            .children(avatar)
            .child(
                div().debug_selector(move || selector.clone()).child(
                    Button::new(
                        SharedString::from(id),
                        owncord_ui::ButtonKind::Primary,
                        Text::new(label),
                    )
                    .leading_icon(glyph)
                    .small()
                    .tab_stop(self.keyed(TileKey::Video(source)))
                    .on_click(move |window, cx| {
                        cx.stop_propagation();
                        me.update(cx, |v, cx| {
                            v.keys_to_tile(source, window, cx);
                            v.play(source, true, cx);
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
                    Button::new(
                        "tile-bring-back",
                        owncord_ui::ButtonKind::Secondary,
                        Text::new(Key::CallBringBack),
                    )
                    .small()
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

    /// The buttons at the top right: stop, pin, full screen and more.
    fn tile_buttons(&self, source: VideoSource, cx: &mut Context<Self>) -> AnyElement {
        let grid = self.grid(cx);
        let (own, plays, pinned) = (grid.own(source), grid.plays(source), grid.pinned(source));
        let popped = grid.popped(source);
        let full = self.full_screen().is_some();
        let key = TileKey::Video(source);
        let mut buttons: Vec<AnyElement> = Vec::new();
        if plays && !own && !full {
            let label = match source.kind {
                VideoKind::Screen => Key::CallStopWatching,
                _ => Key::CallStopCamera,
            };
            buttons.push(self.tile_button(
                "stop",
                IconName::EyeOff,
                label,
                cx,
                move |v, window, cx| {
                    v.keys_to_tile(source, window, cx);
                    v.play(source, false, cx);
                },
            ));
        }
        if !full {
            let (glyph, label) = if pinned {
                (IconName::PinOff, Key::CallUnpin)
            } else {
                (IconName::Pin, Key::CallPin)
            };
            buttons.push(self.tile_button("pin", glyph, label, cx, move |v, _, cx| {
                v.with_grid(cx, |g| g.toggle_pin(source));
            }));
        }
        if !full && !popped {
            buttons.push(self.tile_button(
                "pop-out",
                IconName::PictureInPicture2,
                Key::CallPopOut,
                cx,
                move |v, window, cx| {
                    v.keys_to_tile(source, window, cx);
                    v.pop_out(source, true, cx);
                },
            ));
        }
        if plays && !popped {
            let (glyph, label) = if full {
                (IconName::Minimize, Key::CallExitFullScreen)
            } else {
                (IconName::Maximize, Key::CallFullScreen)
            };
            buttons.push(
                self.tile_button("full", glyph, label, cx, move |v, window, cx| {
                    v.toggle_full_screen(source, window, cx);
                }),
            );
        }
        if !full {
            let (items, opened) = (cx.entity().downgrade(), cx.entity().downgrade());
            buttons.push(
                dark(cx)
                    .debug_selector(|| "tile-more".into())
                    .child(
                        Button::icon("tile-more", IconName::Ellipsis, Text::new(Key::ActionMore))
                            .small()
                            .on_dark(cx)
                            .with_menu_at(
                                MenuSide::BelowEnd,
                                move |cx| menu_of(&items, source, cx),
                                move |open, _, cx| {
                                    opened.update(cx, |v, cx| v.menu_open(key, open, cx)).ok();
                                },
                            ),
                    )
                    .into_any_element(),
            );
        }
        div()
            .debug_selector(|| "tile-buttons".into())
            // A press on a button is not one on the tile.
            .id("tile-buttons")
            .on_mouse_move(cx.listener(move |this, _, _, cx| this.pointer_moved(key, cx)))
            .on_click(|_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .flex_none()
            .flex()
            .gap(px(4.))
            .children(buttons)
            .into_any_element()
    }

    fn tile_button(
        &self,
        id: &'static str,
        glyph: IconName,
        label: Key,
        cx: &mut Context<Self>,
        f: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> AnyElement {
        let me = cx.entity().downgrade();
        dark(cx)
            .debug_selector(move || format!("tile-{id}"))
            .child(
                Button::icon(id, glyph, Text::new(label))
                    .small()
                    .on_dark(cx)
                    .on_click(move |window, cx| {
                        me.update(cx, |v, cx| f(v, window, cx)).ok();
                    }),
            )
            .into_any_element()
    }

    /// Somebody without video, as large as `area` or its parent. A click
    /// opens their profile, a right click their menu.
    fn person_card(
        &self,
        user: UserId,
        size: f32,
        area: Option<(f32, f32)>,
        rows: &RowFocus,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let person = self.grid(cx).person(user).cloned();
        let speaking = person.as_ref().is_some_and(|p| p.speaking);
        let id = tile_id(TileKey::Person(user));
        let selector = id.clone();
        let focus = rows.row(id.clone(), cx);
        let card = focus
            .framed(div().id(id))
            .debug_selector(move || format!("tile-{selector}"))
            .flex_none()
            .map(|d| match area {
                Some((w, h)) => d.w(px(w)).h(px(h)),
                None => d.size_full(),
            })
            .rounded(t.radius.md)
            .overflow_hidden()
            .bg(c.bg_secondary)
            .border_2()
            .border_color(if speaking { c.green } else { c.border })
            .focus_visible(move |s| s.border_color(c.focus_ring))
            .child(self.face(person.as_ref(), size, cx))
            .child(name_plate(person.as_ref(), (false, false), cx));
        let Some((session, _)) = self.grid(cx).place() else {
            return card.into_any_element();
        };
        let person = Person { session, user };
        let card = opens_person(
            card.hover(move |s| s.border_color(c.border_strong)),
            opens_profile(person),
        );
        context_menu(card, move |cx| person_menu(person, cx)).into_any_element()
    }

    /// Everybody as cards: nobody shows video.
    pub(crate) fn people_cards(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::of(cx);
        let users: Vec<UserId> = self.grid(cx).without_video().map(|p| p.user).collect();
        div()
            .id("call-cards")
            .debug_selector(|| "call-cards".into())
            .size_full()
            .overflow_y_scroll()
            .track_scroll(self.people.scroll())
            .flex()
            .flex_col()
            // Centred while they fit, scrolled from the start when not.
            .child(div().flex_1())
            .child(
                div()
                    .flex_none()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .justify_center()
                    .gap(t.space.s2)
                    .children(
                        (users.into_iter())
                            .map(|u| self.person_card(u, 56., Some(BIG_CARD), &self.people, cx)),
                    ),
            )
            .child(div().flex_1())
            .into_any_element()
    }

    /// The strip with the people without video.
    pub(crate) fn people_strip(
        &self,
        area: PackRect,
        side: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = *Theme::of(cx);
        let users: Vec<UserId> = self.grid(cx).without_video().map(|p| p.user).collect();
        let cards: Vec<_> = users
            .into_iter()
            .map(|u| self.person_card(u, 36., Some(CARD), &self.people, cx))
            .collect();
        div()
            .id("call-strip")
            .debug_selector(|| "call-strip".into())
            .absolute()
            .left(px(area.x))
            .top(px(area.y))
            .w(px(area.width))
            .h(px(area.height))
            .track_scroll(self.people.scroll())
            .p(t.space.s2)
            .flex()
            .gap(t.space.s2)
            .map(|d| {
                if side {
                    d.flex_col().items_center().overflow_y_scroll()
                } else {
                    d.items_center().overflow_x_scroll()
                }
            })
            // Centred while they fit, scrolled from the start when not.
            .child(div().flex_1())
            .children(cards)
            .child(div().flex_1())
            .into_any_element()
    }

    /// The menu of the tile of `source` ("..." and a right click).
    pub fn tile_menu(&self, me: &WeakEntity<Self>, source: VideoSource, cx: &App) -> Vec<MenuItem> {
        let grid = self.grid(cx);
        let (own, plays, stage) = (
            grid.own(source),
            grid.plays(source),
            grid.stage() == Some(source),
        );
        let item = |key: Key, f: fn(&mut Self, VideoSource, &mut Window, &mut Context<Self>)| {
            let me = me.clone();
            MenuItem::new(Text::new(key), move |window, cx| {
                me.update(cx, |v, cx| f(v, source, window, cx)).ok();
            })
        };
        let mut items = Vec::new();
        // Over the whole screen there is no room for a profile beside it.
        if self.full_screen().is_none() {
            items.push(item(Key::PersonOpenProfile, |v, s, window, cx| {
                if let Some((session, _)) = v.grid(cx).place() {
                    let at = Bounds::new(window.mouse_position(), gpui::Size::default());
                    let user = s.user;
                    open_profile(Person { session, user }, at, window, cx);
                }
            }));
        }
        if !own {
            items.push(item(Key::CallMessage, |v, s, _, cx| {
                if let Some((session, _)) = v.grid(cx).place() {
                    v.actions.open_dm(session, s.user, cx);
                }
            }));
        }
        if !items.is_empty() {
            items.push(MenuItem::separator());
        }
        let popped = grid.popped(source);
        if popped {
            items.push(item(Key::CallBringBack, |v, s, _, cx| {
                v.pop_out(s, false, cx);
            }));
        } else if plays {
            items.push(if stage {
                item(Key::CallOffStage, |v, _, _, cx| {
                    v.with_grid(cx, |g| g.set_stage(None));
                })
            } else {
                item(Key::CallToStage, |v, s, _, cx| {
                    v.with_grid(cx, |g| g.set_stage(Some(s)));
                })
            });
            items.push(item(Key::CallMenuFullScreen, |v, s, window, cx| {
                v.toggle_full_screen(s, window, cx);
            }));
            items.push(item(Key::CallPopOut, |v, s, _, cx| {
                v.pop_out(s, true, cx);
            }));
        }
        if !popped {
            if plays {
                items.push(MenuItem::separator());
            }
            let size = grid.size(source);
            items.push(
                item(Key::CallSmall, |v, s, _, cx| {
                    v.with_grid(cx, |g| g.set_size(s, TileSize::Small));
                })
                .picked(size == TileSize::Small),
            );
            items.push(
                item(Key::CallMedium, |v, s, _, cx| {
                    v.with_grid(cx, |g| g.set_size(s, TileSize::Medium));
                })
                .picked(size == TileSize::Medium),
            );
            items.push(
                item(Key::CallLarge, |v, s, _, cx| {
                    v.with_grid(cx, |g| g.set_size(s, TileSize::Large));
                })
                .picked(size == TileSize::Large),
            );
            items.push(
                item(Key::CallPin, |v, s, _, cx| {
                    v.with_grid(cx, |g| g.toggle_pin(s));
                })
                .checked(grid.pinned(source)),
            );
        }
        if own && source.kind == VideoKind::Screen {
            return items;
        }
        items.push(MenuItem::separator());
        if own {
            items.push(item(Key::CallHideSelf, |v, _, _, _| {
                set_choice(&v.actions, registry::CALL_SELF_CAMERA, false);
            }));
            items.push(item(Key::CallCameraOff, |v, _, _, cx| {
                v.actions.set_camera(false, cx);
            }));
            return items;
        }
        let label = match (source.kind, plays) {
            (VideoKind::Screen, true) => Key::CallStopWatching,
            (VideoKind::Screen, false) => Key::CallWatch,
            (_, true) => Key::CallStopCamera,
            (_, false) => Key::CallShowCamera,
        };
        items.push(item(label, |v, s, _, cx| {
            let plays = v.grid(cx).plays(s);
            v.play(s, !plays, cx);
        }));
        items
    }
}

/// The dark square under a tile's button: it reads on any picture.
pub(crate) fn dark(cx: &App) -> gpui::Div {
    div()
        .flex_none()
        .rounded(Theme::of(cx).radius.sm)
        .bg(black().opacity(0.72))
        .text_color(gpui::white())
}

fn menu_of(view: &WeakEntity<CallView>, source: VideoSource, cx: &App) -> Vec<MenuItem> {
    view.read_with(cx, |v, cx| v.tile_menu(view, source, cx))
        .unwrap_or_default()
}
