//! The call view (UI-68, layout A): the bar with Stage, Grid and View on
//! top, the tiles in the middle, the call's buttons below. What is shown
//! and where comes from the view models' `CallGrid`; this view opens a
//! [`Surface`] for each video that plays and draws them. The panel of a DM's
//! call has the tiles without the bars.

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    App, Context, ElementId, Entity, FocusHandle, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, Render, Size, Styled as _, Subscription, Task, Window, div,
    prelude::FluentBuilder as _, px,
};
use owncord_client::types::{ChannelId, SessionId, VideoKind, VideoSource};
use owncord_ui::RowFocus;
use owncord_viewmodel::{CallGrid, StreamEnded, TileKey, ViewModels};

use super::dm_tiles_shown;
use super::dock::DOCK;
use super::full_screen::Full;
use super::surface::{Shape, Surface, open_source, tell_shape};
use super::tile::tile_id;
use super::watching::say_ended;
use crate::actions::CallActions;
use crate::key_bindings::{CALL_CONTEXT, ToggleFullScreen};
use crate::music::Music;
use crate::people::shared_volumes::Volume;
use crate::popout::{Press, on_tab};
use crate::preview::{CameraPreview, PreviewPlace};
use crate::share::{AboveButtons, ScreenShares};
use crate::{Own, above_buttons};

/// How long a tile's buttons stay without a move of the pointer (UI-70).
pub const CONTROLS_IDLE: Duration = Duration::from_millis(2500);

/// Runs `rest` once the pointer has not moved for [`CONTROLS_IDLE`]; while
/// something is dragged, such as a volume, it waits on. A move drops the task
/// and starts another.
pub(crate) fn when_idle<V: 'static>(
    cx: &mut Context<V>,
    rest: impl FnOnce(&mut V, &mut Context<V>) + 'static,
) -> Task<()> {
    cx.spawn(async move |this, cx| {
        loop {
            cx.background_executor().timer(CONTROLS_IDLE).await;
            if !cx.update(|cx| cx.has_active_drag()) {
                break;
            }
        }
        this.update(cx, rest).ok();
    })
}

/// The tile the pointer is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Pointer {
    pub(super) on: TileKey,
    /// It has not moved for [`CONTROLS_IDLE`].
    idle: bool,
}

/// The call view.
pub struct CallView {
    pub(crate) models: Entity<ViewModels>,
    pub(crate) actions: Rc<dyn CallActions>,
    pub(crate) preview: Entity<CameraPreview>,
    pub(crate) shares: Entity<ScreenShares>,
    pub(crate) music: Entity<Music>,
    /// The volume of each shared sound the user hears.
    pub(crate) volumes: Vec<Volume>,
    pub(super) above: Entity<AboveButtons>,
    /// Which window it is in.
    pub(crate) at: PreviewPlace,
    /// Where the bar was pressed, to move the window with it.
    pub(crate) press: Press,
    /// It was on the screen at the last change.
    shown: bool,
    place: Option<(SessionId, ChannelId)>,
    pub(super) surfaces: HashMap<VideoSource, (Entity<Surface>, [Subscription; 2])>,
    /// The size of the space for the tiles at the last frame.
    pub(super) area: Rc<Cell<Size<Pixels>>>,
    pub(super) pointer: Option<Pointer>,
    /// The tile whose "..." menu is open: its buttons stay.
    menu: Option<TileKey>,
    pub(super) full: Option<Full>,
    /// The grid was told that a tile of this view covers the main window.
    pub(super) covers: bool,
    /// The video the last single click was on.
    clicked: Option<VideoSource>,
    /// The last press on a tile was the second of a double click.
    pub(super) twice: bool,
    idle: Option<Task<()>>,
    pub(super) focus: FocusHandle,
    /// The tiles with the keyboard (D-510).
    pub(crate) tiles: RowFocus,
    /// The same for the people without video.
    pub(crate) people: RowFocus,
    /// The tile whose buttons show because the keyboard is in it.
    keyed: Option<ElementId>,
    /// What Tab stays in while a tile has the whole screen.
    pub(crate) layer: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl CallView {
    /// The view over `models`.
    pub(crate) fn new(
        models: Entity<ViewModels>,
        actions: Rc<dyn CallActions>,
        own: Own,
        at: PreviewPlace,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let m = models.read(cx);
        let (grid, voice, navigator) = (m.call_grid.clone(), m.voice.clone(), m.navigator.clone());
        let focus = cx.focus_handle();
        let share_button = own.shares.read(cx).button(at).clone();
        let subs = vec![
            cx.on_focus_out(&focus, window, |this, _, window, cx| {
                this.end_full_screen_without_focus(window, cx);
            }),
            // What took the focus while another window was in front.
            cx.observe_window_activation(window, |this, window, cx| {
                this.end_full_screen_without_focus(window, cx);
            }),
            on_tab(window, cx, |this, cx| {
                if let Some(on) = this.full_screen() {
                    this.pointer_moved(TileKey::Video(on), cx);
                }
            }),
            cx.observe_in(&grid, window, |this, _, window, cx| this.sync(window, cx)),
            cx.subscribe(&grid, |this: &mut Self, _, over: &StreamEnded, cx| {
                if this.full_screen() == Some(over.source) {
                    say_ended(over, cx);
                }
            }),
            cx.observe_in(&navigator, window, |this, _, window, cx| {
                this.sync(window, cx);
            }),
            // A DM's panel may have no room for the tiles any more.
            cx.observe_window_bounds(window, |this, window, cx| this.sync(window, cx)),
            // The buttons show the user's own controls and the call's state.
            cx.observe(&voice, |_, _, cx| cx.notify()),
            cx.observe(&share_button, |_, _, cx| cx.notify()),
            // Its volume changed, here or in another window.
            cx.observe_in(&own.music, window, |this, _, window, cx| {
                this.sync_volumes(window, cx);
            }),
        ];
        let mut view = Self {
            above: above_buttons(&own, at, window, cx),
            models,
            actions,
            preview: own.preview,
            shares: own.shares,
            music: own.music,
            volumes: Vec::new(),
            at,
            press: Press::default(),
            shown: false,
            place: None,
            surfaces: HashMap::new(),
            area: Rc::default(),
            pointer: None,
            menu: None,
            full: None,
            covers: false,
            clicked: None,
            twice: false,
            idle: None,
            tiles: RowFocus::around(focus.clone()),
            people: RowFocus::around(focus.clone()),
            keyed: None,
            layer: cx.focus_handle(),
            focus,
            _subscriptions: subs,
        };
        view.sync(window, cx);
        view
    }

    pub(crate) fn grid<'a>(&self, cx: &'a App) -> &'a CallGrid {
        self.models.read(cx).call_grid.read(cx)
    }

    /// Changes the grid and redraws whoever shows it.
    pub(crate) fn with_grid(&self, cx: &mut App, f: impl FnOnce(&mut CallGrid)) {
        let grid = self.models.read(cx).call_grid.clone();
        grid.update(cx, |g, cx| {
            f(g);
            cx.notify();
        });
    }

    /// Opens a surface for each video that plays, closes the others, and
    /// stops the pictures while the call is not on the screen.
    pub(super) fn sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let m = self.models.read(cx);
        let grid = m.call_grid.read(cx);
        let shown = match self.at {
            PreviewPlace::CallWindow => grid.out(),
            PreviewPlace::DmPanel => dm_tiles_shown(m, window, cx),
            _ => m.call_open(cx) && m.navigator.read(cx).settings().is_none(),
        };
        let place = grid.place();
        let playing: Vec<VideoSource> = grid
            .videos()
            .filter(|v| grid.plays(*v) && !grid.popped(*v))
            .collect();
        if self.place != place {
            self.place = place;
            self.surfaces.clear();
            self.pointer = None;
            self.menu = None;
        }
        self.surfaces.retain(|v, _| playing.contains(v));
        if let Some((session, _)) = place {
            for source in playing {
                if self.surfaces.contains_key(&source) {
                    continue;
                }
                let view = self.actions.videos().open(session, source);
                let own = (&self.actions, self.shares.downgrade());
                let surface = open_source(view, source, &self.models, own, window, cx);
                let screen = source.kind == VideoKind::Screen;
                surface.update(cx, |s, cx| {
                    s.allow_zoom(screen, self.focus.clone(), cx);
                    if screen {
                        s.count(cx);
                    }
                });
                let subs = [
                    cx.subscribe(&surface, move |this, _, shape: &Shape, cx| {
                        let grid = this.models.read(cx).call_grid.clone();
                        tell_shape(&grid, source, *shape, cx);
                    }),
                    // Its first picture, and a refusal, change the tile.
                    cx.observe(&surface, |_, _, cx| cx.notify()),
                ];
                self.surfaces.insert(source, (surface, subs));
            }
        }
        if self
            .full
            .is_some_and(|f| !shown || !self.surfaces.contains_key(&f.on))
        {
            self.leave_full_screen(window, cx);
        }
        self.tell_covers(cx);
        // Under a tile over the whole screen the others are not seen.
        let full = self.full_screen();
        let stage = self.grid(cx).stage();
        for (source, (surface, _)) in &self.surfaces {
            let hidden = !shown || full.is_some_and(|on| on != *source);
            let corners = self.corners(*source, cx);
            // A small camera has no bars beside it.
            let large = full == Some(*source) || stage == Some(*source);
            surface.update(cx, |s, cx| {
                s.set_corners(corners);
                s.set_fills(source.kind == VideoKind::Camera && !large);
                s.set_hidden(hidden, cx);
            });
        }
        self.sync_volumes(window, cx);
        // The preview above this view's button goes with it, and so does the
        // camera it opened.
        let at = self.at;
        if std::mem::replace(&mut self.shown, shown) && !shown {
            self.preview.update(cx, |p, cx| {
                if p.place() == Some(at) {
                    p.close(cx);
                }
            });
            self.shares.update(cx, |s, cx| s.left(at, cx));
        }
        cx.notify();
    }

    /// The surface of `source`, while it plays.
    pub fn surface(&self, source: VideoSource) -> Option<&Entity<Surface>> {
        self.surfaces.get(&source).map(|s| &s.0)
    }

    /// Whether the tile `key` shows its buttons.
    pub fn controls_shown(&self, key: TileKey) -> bool {
        self.menu == Some(key)
            || self.pointer.is_some_and(|p| p.on == key && !p.idle)
            || self.keyed(key)
    }

    /// The pointer moved on the tile `key`.
    pub(crate) fn pointer_moved(&mut self, key: TileKey, cx: &mut Context<Self>) {
        let now = Some(Pointer {
            on: key,
            idle: false,
        });
        if std::mem::replace(&mut self.pointer, now) != now {
            cx.notify();
        }
        self.idle = Some(when_idle(cx, |this, cx| {
            if let Some(p) = &mut this.pointer {
                p.idle = true;
                cx.notify();
            }
        }));
    }

    /// The pointer left the tile `key`.
    pub(crate) fn pointer_left(&mut self, key: TileKey, cx: &mut Context<Self>) {
        // Moving the volume goes on outside the tile.
        if cx.has_active_drag() {
            return;
        }
        if self.pointer.take_if(|p| p.on == key).is_some() {
            self.idle = None;
            cx.notify();
        }
    }

    /// The "..." menu of the tile `key` opened or closed.
    pub(crate) fn menu_open(&mut self, key: TileKey, open: bool, cx: &mut Context<Self>) {
        self.menu = open.then_some(key);
        cx.notify();
    }

    /// Where the view takes its keys.
    pub(crate) fn keys(&self) -> FocusHandle {
        self.focus.clone()
    }

    /// The keyboard goes from a button of the tile of `source`, which may be
    /// gone in a moment, to the tile. Returns whether it was in there.
    pub(crate) fn keys_to_tile(
        &self,
        source: VideoSource,
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        let tile = tile_id(TileKey::Video(source)).into();
        self.tiles.holder(window, cx).as_ref() == Some(&tile) && self.tiles.focus(&tile, window, cx)
    }

    /// `back` takes the keys when the map of `source` goes.
    pub(super) fn keys_from_map(&self, source: VideoSource, back: FocusHandle, cx: &mut App) {
        if let Some((surface, _)) = self.surfaces.get(&source) {
            surface.update(cx, |s, _| s.keys_back(back));
        }
    }

    /// Whether the tile `key` has the keyboard in it.
    pub(crate) fn keyed(&self, key: TileKey) -> bool {
        (self.keyed.as_ref()).is_some_and(|on| *on == tile_id(key).into())
    }

    /// A click on the tile of `source`: it goes on the stage; a video that
    /// waits starts, a second click shows it over the whole screen. Further
    /// quick ones change nothing.
    pub(crate) fn click_tile(
        &mut self,
        source: VideoSource,
        clicks: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let double = clicks == 2;
        // The first click of a double click moves the tiles, so the second
        // one may land on another.
        let source = match clicks {
            0 | 1 => *self.clicked.insert(source),
            2 => self.clicked.take().unwrap_or(source),
            _ => return,
        };
        if self.grid(cx).popped(source) {
            return;
        }
        if !self.grid(cx).plays(source) {
            self.play(source, true, cx);
            return;
        }
        if double {
            self.toggle_full_screen(source, window, cx);
        } else if self.full.is_none() {
            self.with_grid(cx, |g| g.set_stage(Some(source)));
        }
    }

    /// Plays or stops `source`.
    pub(crate) fn play(&self, source: VideoSource, on: bool, cx: &mut App) {
        self.with_grid(cx, |g| {
            g.play(source, on);
        });
    }

    /// Moves `source` to a window of its own, or back.
    pub(crate) fn pop_out(&self, source: VideoSource, out: bool, cx: &mut App) {
        self.with_grid(cx, |g| {
            g.pop_out(source, out);
        });
    }

    fn on_key(&mut self, ev: &gpui::KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if ev.keystroke.key == "escape" && self.full.is_some() {
            self.leave_full_screen(window, cx);
            cx.stop_propagation();
            self.sync(window, cx);
        } else if self.tiles.on_key(ev, window, cx) || self.people.on_key(ev, window, cx) {
            cx.stop_propagation();
        }
    }
}

impl Render for CallView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let by_key = window.last_input_was_keyboard();
        self.keyed = self.tiles.holder(window, cx).filter(|on| {
            if self.tiles.is_on(on, window) {
                // Over the whole screen it has the keyboard all the time.
                by_key && self.full.is_none()
            } else {
                // The button would go from under the keyboard with the pointer.
                by_key || self.keyed.as_ref() == Some(on)
            }
        });
        self.tiles.begin();
        self.people.begin();
        let full = self.full.map(|f| self.full_layer(f.on, window, cx));
        let tiles = full.is_none();
        let bars = tiles && self.at != PreviewPlace::DmPanel;
        let view = div()
            .id("call-view")
            .debug_selector(|| "call-view".into())
            .key_context(CALL_CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &ToggleFullScreen, window, cx| {
                this.on_full_screen_key(window, cx);
            }))
            .on_key_down(cx.listener(Self::on_key))
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .when(bars, |d| d.child(self.top_bar(cx)))
            .when(tiles, |d| d.child(self.stage(cx)))
            .when(bars, |d| {
                d.child(self.dock(cx)).child(
                    div()
                        .absolute()
                        .left(px(12.))
                        .bottom(px(DOCK + 8.))
                        .child(self.above.clone()),
                )
            })
            .children(full);
        let stage = self.grid(cx).stage().map(TileKey::Video);
        self.tiles.end(stage.map(|on| tile_id(on).into()).as_ref());
        self.people.end(None);
        view
    }
}
