//! The menu of one tile ("..." and a right click).

use gpui::{App, Bounds, Context, WeakEntity, Window};
use owncord_client::settings::registry;
use owncord_client::types::{VideoKind, VideoSource};
use owncord_services::{Person, open_profile};
use owncord_ui::{Key, MenuItem, Text};
use owncord_viewmodel::TileSize;

use super::call_view::CallView;
use crate::follow::set_choice;

impl CallView {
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

pub(super) fn menu_of(view: &WeakEntity<CallView>, source: VideoSource, cx: &App) -> Vec<MenuItem> {
    view.read_with(cx, |v, cx| v.tile_menu(view, source, cx))
        .unwrap_or_default()
}
