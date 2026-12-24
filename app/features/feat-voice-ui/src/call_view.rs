//! The call view (UI-68, layout A): the bar with Stage, Grid and View on
//! top, the tiles in the middle, the call's buttons below. What is shown
//! and where comes from the view models' `CallGrid`; this view opens a
//! [`Surface`] for each video that plays and draws them.

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    AnyElement, App, Context, ElementId, Entity, FocusHandle, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, Render, Size, Styled as _, Subscription, Task, WeakEntity, Window,
    anchored, canvas, deferred, div, point, prelude::FluentBuilder as _, px,
};
use owncord_client::types::{ChannelId, SessionId, VideoKind, VideoSource};
use owncord_ui::kit::FocusTrapElement as _;
use owncord_ui::{Key, RowFocus, Text, Theme};
use owncord_viewmodel::{CallGrid, PeoplePlace, StreamEnded, TileKey, ViewModels};

use crate::music::Music;
use crate::popout::{Press, on_tab};
use crate::preview::{CameraPreview, PreviewPlace};
use crate::share::{AboveButtons, ScreenShares};
use crate::surface::{Shape, Surface, open, open_own};
use crate::tile::tile_id;
use crate::volume::Volume;
use crate::watching::say_ended;
use crate::{CALL_CONTEXT, CallActions, Own, ToggleFullScreen};

/// A tile lower than this has room for one button and no words.
const LOW_TILE: f32 = 112.;

/// How long a tile's buttons stay without a move of the pointer (UI-70).
pub const CONTROLS_IDLE: Duration = Duration::from_millis(2500);

/// The tile the pointer is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Pointer {
    on: TileKey,
    /// It has not moved for [`CONTROLS_IDLE`].
    idle: bool,
}

/// A tile over the whole screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Full {
    on: VideoSource,
    /// The window filled the screen before.
    was: bool,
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
    above: Entity<AboveButtons>,
    /// Which window it is in.
    pub(crate) at: PreviewPlace,
    /// Where the bar was pressed, to move the window with it.
    pub(crate) press: Press,
    /// It was on the screen at the last change.
    shown: bool,
    place: Option<(SessionId, ChannelId)>,
    surfaces: HashMap<VideoSource, (Entity<Surface>, [Subscription; 2])>,
    /// The size of the space for the tiles at the last frame.
    area: Rc<Cell<Size<Pixels>>>,
    pointer: Option<Pointer>,
    /// The tile whose "..." menu is open: its buttons stay.
    menu: Option<TileKey>,
    full: Option<Full>,
    /// The video the last single click was on.
    clicked: Option<VideoSource>,
    idle: Option<Task<()>>,
    focus: FocusHandle,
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
            // The buttons show the user's own controls and the call's state.
            cx.observe(&voice, |_, _, cx| cx.notify()),
            // Its volume changed, here or in another window.
            cx.observe_in(&own.music, window, |this, _, window, cx| {
                this.sync_volumes(window, cx);
            }),
        ];
        let mut view = Self {
            above: crate::above_buttons(&own, at, window, cx),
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
            clicked: None,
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
    fn sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let m = self.models.read(cx);
        let grid = m.call_grid.read(cx);
        let shown = match self.at {
            PreviewPlace::CallWindow => grid.out(),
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
                let grid = self.models.read(cx).call_grid.read(cx);
                let surface = if grid.own(source) && source.kind == VideoKind::Camera {
                    open_own(view, &self.models, window, cx)
                } else {
                    open(view, window, cx)
                };
                let corners = Theme::of(cx).radius.md;
                let screen = source.kind == VideoKind::Screen;
                surface.update(cx, |s, cx| {
                    s.set_corners(corners);
                    s.allow_zoom(screen, self.focus.clone(), cx);
                    if screen {
                        s.count(cx);
                    }
                });
                let subs = [
                    cx.subscribe(&surface, move |this, _, shape: &Shape, cx| {
                        this.shape(source, *shape, cx);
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
        // Under a tile over the whole screen the others are not seen.
        let full = self.full_screen();
        for (source, (surface, _)) in &self.surfaces {
            let hidden = !shown || full.is_some_and(|on| on != *source);
            surface.update(cx, |s, cx| s.set_hidden(hidden, cx));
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

    fn shape(&self, source: VideoSource, shape: Shape, cx: &mut App) {
        let grid = self.models.read(cx).call_grid.clone();
        grid.update(cx, |g, cx| {
            if g.set_shape(source, shape.0, shape.1) {
                cx.notify();
            }
        });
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

    /// The tile over the whole screen.
    pub fn full_screen(&self) -> Option<VideoSource> {
        self.full.map(|f| f.on)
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
        self.idle = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(CONTROLS_IDLE).await;
            this.update(cx, |this, cx| {
                match this.pointer {
                    // The volume is being moved.
                    Some(p) if cx.has_active_drag() => this.pointer_moved(p.on, cx),
                    Some(ref mut p) => p.idle = true,
                    None => {}
                }
                cx.notify();
            })
            .ok();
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
        self.tiles.holder(window, cx).as_ref() == Some(&tile) && self.tiles.go_to(&tile, window, cx)
    }

    /// `back` takes the keys when the map of `source` goes.
    fn keys_from_map(&self, source: VideoSource, back: FocusHandle, cx: &mut App) {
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

    /// Shows `source` over the whole screen, or ends that.
    pub fn toggle_full_screen(
        &mut self,
        source: VideoSource,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.full.is_some() {
            self.leave_full_screen(window, cx);
        } else if self.surfaces.contains_key(&source) {
            let was = window.is_fullscreen();
            if !was {
                window.toggle_fullscreen();
            }
            self.full = Some(Full { on: source, was });
            self.keys_from_map(source, self.layer.clone(), cx);
            if !self.keys_to_tile(source, window, cx) {
                window.focus(&self.layer, cx);
            }
        }
        self.sync(window, cx);
    }

    fn leave_full_screen(&mut self, window: &mut Window, cx: &mut App) {
        let Some(full) = self.full.take() else {
            return;
        };
        self.keys_from_map(full.on, self.focus.clone(), cx);
        // What had the keyboard goes with the layer.
        if self.layer.contains_focused(window, cx)
            && !(self.surfaces.contains_key(&full.on) && self.keys_to_tile(full.on, window, cx))
        {
            window.focus(&self.focus, cx);
        }
        // The user may have left it already with the window's own key.
        if !full.was && window.is_fullscreen() {
            window.toggle_fullscreen();
        }
    }

    /// A dialog that opened has the focus: it must not sit under the video.
    fn end_full_screen_without_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.full.is_some()
            && window.is_window_active()
            && !self.focus.contains_focused(window, cx)
        {
            self.leave_full_screen(window, cx);
            self.sync(window, cx);
        }
    }

    /// F: the tile with the keyboard, else the one under the pointer, else
    /// the one on the stage, else the only one.
    fn on_full_screen_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let under = self.pointer.and_then(|p| match p.on {
            TileKey::Video(v) => Some(v),
            TileKey::Music(_) | TileKey::Person(_) => None,
        });
        let only = || {
            let mut all = self.surfaces.keys();
            all.next().copied().filter(|_| all.next().is_none())
        };
        let keyed = self.tiles.holder(window, cx).and_then(|on| {
            let of = |v: &VideoSource| ElementId::from(tile_id(TileKey::Video(*v))) == on;
            self.surfaces.keys().copied().find(of)
        });
        let on = self
            .full_screen()
            .or(keyed)
            .or(under)
            .or_else(|| self.grid(cx).stage())
            .or_else(only);
        if let Some(on) = on {
            self.toggle_full_screen(on, window, cx);
        }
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

    /// The tiles, each at its place.
    fn placed(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let area = self.area.get();
        let (w, h) = (f32::from(area.width), f32::from(area.height));
        if w <= 0. || h <= 0. {
            return Vec::new();
        }
        let layout = self.grid(cx).layout(w, h);
        let mut out: Vec<AnyElement> = Vec::new();
        for (key, rect) in layout.tiles {
            out.push(
                div()
                    .absolute()
                    .left(px(rect.x))
                    .top(px(rect.y))
                    .w(px(rect.width))
                    .h(px(rect.height))
                    .child(self.tile(key, rect.height < LOW_TILE, cx))
                    .into_any_element(),
            );
        }
        match layout.people {
            PeoplePlace::Hidden => {}
            PeoplePlace::Cards => out.push(self.people_cards(cx)),
            PeoplePlace::Strip { area, side } => out.push(self.people_strip(area, side, cx)),
        }
        out
    }

    /// The width of the space for the tiles; 0 before the first frame.
    pub(crate) fn width(&self) -> f32 {
        f32::from(self.area.get().width)
    }

    /// Whether the strip with the people can show now (the People button).
    pub(crate) fn strip_works(&self, cx: &App) -> bool {
        let area = self.area.get();
        let (w, h) = (f32::from(area.width), f32::from(area.height));
        w > 0. && h > 0. && self.grid(cx).layout(w, h).strip_works
    }

    /// The space for the tiles, which reports its size.
    fn stage(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = *Theme::of(cx);
        let (area, me) = (Rc::clone(&self.area), cx.entity().downgrade());
        let tiles = self.placed(cx);
        let alone = self.grid(cx).people().len() == 1 && self.grid(cx).videos().next().is_none();
        div()
            .debug_selector(|| "call-tiles".into())
            .relative()
            .flex_1()
            .min_h_0()
            .mx(px(10.))
            .overflow_hidden()
            .child(
                canvas(
                    move |bounds, _, cx| report(&area, bounds.size, &me, cx),
                    |_, (), _, _| {},
                )
                .absolute()
                .inset_0(),
            )
            .children(tiles)
            .when(alone, |d| {
                d.child(
                    div()
                        .absolute()
                        .bottom(t.space.s4)
                        .w_full()
                        .text_center()
                        .text_size(t.text.sm)
                        .text_color(t.colors.text_muted)
                        .child(Text::new(Key::CallAlone).resolve()),
                )
            })
    }

    /// The tile over the whole screen, on top of the app. The call card and
    /// the toasts are deferred too and come after it.
    fn full_layer(
        &self,
        on: VideoSource,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let size = window.viewport_size();
        deferred(
            anchored().position(point(px(0.), px(0.))).child(
                div()
                    .debug_selector(|| "call-full-screen".into())
                    .occlude()
                    .w(size.width)
                    .h(size.height)
                    .bg(gpui::black())
                    .child(self.tile(TileKey::Video(on), false, cx))
                    .focus_trap("call-full-screen", &self.layer),
            ),
        )
    }
}

/// Keeps the space for the tiles; another size draws them again.
fn report(
    area: &Rc<Cell<Size<Pixels>>>,
    size: Size<Pixels>,
    view: &WeakEntity<CallView>,
    cx: &mut App,
) {
    if area.replace(size) != size {
        let view = view.clone();
        cx.defer(move |cx| drop(view.update(cx, |_, cx| cx.notify())));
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
        let bars = full.is_none();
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
            .when(bars, |d| {
                d.child(self.top_bar(cx))
                    .child(self.stage(cx))
                    .child(self.dock(cx))
                    .child(
                        div()
                            .absolute()
                            .left(px(10.))
                            .bottom(px(80.))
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
