//! The menu of a tile: "...", a right click on it, or Shift+F10.

use gpui::{App, Bounds, Context, WeakEntity, Window};
use owncord_client::settings::registry;
use owncord_client::types::{VideoKind, VideoSource};
use owncord_services::{Person, open_profile};
use owncord_ui::kit::IconName;
use owncord_ui::{Key, MenuItem, Text};
use owncord_viewmodel::TileSize;

use crate::follow::set_choice;
use crate::view::call_view::CallView;

/// What an entry of a tile's menu does.
type Run = fn(&mut CallView, VideoSource, &mut Window, &mut Context<CallView>);

/// Makes the entries of one tile's menu.
struct Entries<'a> {
    view: &'a WeakEntity<CallView>,
    source: VideoSource,
}

impl Entries<'_> {
    fn item(&self, key: Key, glyph: IconName, run: Run) -> MenuItem {
        self.plain(key, run).icon(glyph)
    }

    fn plain(&self, key: Key, run: Run) -> MenuItem {
        let (view, source) = (self.view.clone(), self.source);
        MenuItem::new(Text::new(key), move |window, cx| {
            view.update(cx, |v, cx| run(v, source, window, cx)).ok();
        })
    }

    fn size(&self, key: Key, now: TileSize, size: TileSize, run: Run) -> MenuItem {
        self.plain(key, run).picked(now == size)
    }
}

/// `groups` with a line between those that have entries.
fn lined(groups: impl IntoIterator<Item = Vec<MenuItem>>) -> Vec<MenuItem> {
    let mut items: Vec<MenuItem> = Vec::new();
    for group in groups.into_iter().filter(|g| !g.is_empty()) {
        if !items.is_empty() {
            items.push(MenuItem::separator());
        }
        items.extend(group);
    }
    items
}

impl CallView {
    /// The menu of the tile of `source`.
    pub fn tile_menu(&self, me: &WeakEntity<Self>, source: VideoSource, cx: &App) -> Vec<MenuItem> {
        let e = Entries { view: me, source };
        let screen = source.kind == VideoKind::Screen;
        lined([
            self.volume_entries(me, source.user, screen, cx),
            self.person_group(&e, cx),
            self.place_group(&e, cx),
            self.arrange_group(&e, cx),
            self.play_group(&e, cx),
        ])
    }

    fn person_group(&self, e: &Entries<'_>, cx: &App) -> Vec<MenuItem> {
        let mut items = Vec::new();
        // Over the whole screen there is no room for a profile beside it.
        if self.full_screen().is_none() {
            let run: Run = |v, s, window, cx| {
                if let Some((session, _)) = v.grid(cx).place() {
                    let at = Bounds::new(window.mouse_position(), gpui::Size::default());
                    let user = s.user;
                    open_profile(Person { session, user }, at, window, cx);
                }
            };
            items.push(e.item(Key::PersonOpenProfile, IconName::User, run));
        }
        if !self.grid(cx).own(e.source) {
            let run: Run = |v, s, _, cx| {
                if let Some((session, _)) = v.grid(cx).place() {
                    v.actions.open_dm(session, s.user, cx);
                }
            };
            items.push(e.item(Key::CallMessage, IconName::MessageSquare, run));
        }
        items
    }

    /// The stage, the whole screen and a window of its own.
    fn place_group(&self, e: &Entries<'_>, cx: &App) -> Vec<MenuItem> {
        let grid = self.grid(cx);
        if grid.popped(e.source) {
            let back: Run = |v, s, _, cx| v.pop_out(s, false, cx);
            return vec![e.item(Key::CallBringBack, IconName::PictureInPicture2, back)];
        }
        if !grid.plays(e.source) {
            return Vec::new();
        }
        let stage = if grid.stage() == Some(e.source) {
            e.item(Key::CallOffStage, IconName::LayoutGrid, |v, _, _, cx| {
                v.with_grid(cx, |g| g.set_stage(None));
            })
        } else {
            e.item(Key::CallToStage, IconName::Monitor, |v, s, _, cx| {
                v.with_grid(cx, |g| g.set_stage(Some(s)));
            })
        };
        let full: Run = |v, s, window, cx| v.toggle_full_screen(s, window, cx);
        let (label, glyph) = match self.full_screen() {
            Some(_) => (Key::CallMenuExitFullScreen, IconName::Minimize),
            None => (Key::CallMenuFullScreen, IconName::Maximize),
        };
        let out: Run = |v, s, _, cx| v.pop_out(s, true, cx);
        vec![
            stage,
            e.item(label, glyph, full),
            e.item(Key::CallPopOut, IconName::PictureInPicture2, out),
        ]
    }

    /// Its size in the grid, and the pin.
    fn arrange_group(&self, e: &Entries<'_>, cx: &App) -> Vec<MenuItem> {
        let grid = self.grid(cx);
        // Over the whole screen it has no place among the others.
        if grid.popped(e.source) || self.full_screen().is_some() {
            return Vec::new();
        }
        let now = grid.size(e.source);
        vec![
            e.size(Key::CallSmall, now, TileSize::Small, |v, s, _, cx| {
                v.with_grid(cx, |g| g.set_size(s, TileSize::Small));
            }),
            e.size(Key::CallMedium, now, TileSize::Medium, |v, s, _, cx| {
                v.with_grid(cx, |g| g.set_size(s, TileSize::Medium));
            }),
            e.size(Key::CallLarge, now, TileSize::Large, |v, s, _, cx| {
                v.with_grid(cx, |g| g.set_size(s, TileSize::Large));
            }),
            e.item(Key::CallPin, IconName::Pin, |v, s, _, cx| {
                v.with_grid(cx, |g| g.toggle_pin(s));
            })
            .checked(grid.pinned(e.source)),
        ]
    }

    /// The end of watching it, or of showing it.
    fn play_group(&self, e: &Entries<'_>, cx: &App) -> Vec<MenuItem> {
        let grid = self.grid(cx);
        let screen = e.source.kind == VideoKind::Screen;
        if grid.own(e.source) {
            if screen {
                return Vec::new();
            }
            return vec![
                e.item(Key::CallHideSelf, IconName::EyeOff, |v, _, _, _| {
                    set_choice(&v.actions, registry::CALL_SELF_CAMERA, false);
                }),
                e.item(Key::CallCameraOff, IconName::Video, |v, _, _, cx| {
                    v.actions.set_camera(false, cx);
                }),
            ];
        }
        let (label, glyph) = match (screen, grid.plays(e.source)) {
            (true, true) => (Key::CallStopWatching, IconName::EyeOff),
            (true, false) => (Key::CallWatch, IconName::Eye),
            (false, true) => (Key::CallStopCamera, IconName::EyeOff),
            (false, false) => (Key::CallShowCamera, IconName::Eye),
        };
        vec![e.item(label, glyph, |v, s, _, cx| {
            let plays = v.grid(cx).plays(s);
            v.play(s, !plays, cx);
        })]
    }
}

pub(crate) fn menu_of(view: &WeakEntity<CallView>, source: VideoSource, cx: &App) -> Vec<MenuItem> {
    view.read_with(cx, |v, cx| v.tile_menu(view, source, cx))
        .unwrap_or_default()
}
