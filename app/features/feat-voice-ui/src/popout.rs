//! Windows of their own (UI-71): one video, or the whole call. The view
//! models' `CallGrid` says what is popped out; [`init`] opens and closes the
//! windows for it. A window the user closes brings its video or call back.

use std::cell::Cell;
use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::rc::Rc;

use gpui::{
    AnyWindowHandle, App, AppContext as _, Bounds, ClickEvent, Context, Entity, FocusHandle,
    InteractiveElement as _, IntoElement, MouseButton, ParentElement as _, Pixels, Point, Render,
    Size, StatefulInteractiveElement as _, Styled as _, Subscription, Task, Window, WindowBounds,
    WindowId, WindowOptions, black, div, linear_color_stop, linear_gradient,
    prelude::FluentBuilder as _, px, size,
};
use owncord_client::types::{VideoKind, VideoSource, VideoState};
use owncord_ui::chrome::{TopBarControl as _, request_client_decorations, window_frame};
use owncord_ui::components::live_badge;
use owncord_ui::kit::IconName;
use owncord_ui::{Button, Key, Text, Theme};
use owncord_viewmodel::ViewModels;

use crate::call_view::{CONTROLS_IDLE, CallView};
use crate::preview::{CameraPreview, PreviewPlace};
use crate::surface::{Shape, Surface, open, open_own};
use crate::tile::shown_name;
use crate::{CallActions, ToggleFullScreen};

/// The key context of a video's own window.
pub const POP_OUT_CONTEXT: &str = "CallPopOut";

/// The width of a video's window at first; its height follows the picture.
const WIDTH: f32 = 720.;
/// The least size of a video's window.
const MIN: (f32, f32) = (240., 135.);
/// The size of the call's window at first, and the least one.
const CALL: ((f32, f32), (f32, f32)) = ((960., 620.), (420., 320.));
/// How far the pointer goes before a press moves the window.
const DRAG: f32 = 4.;

/// Where the pointer pressed, until it moves the window or lets go.
pub(crate) type Press = Rc<Cell<Option<Point<Pixels>>>>;

/// Makes `el` move its window when it is dragged; clicks still reach it.
pub(crate) fn movable(
    el: gpui::Stateful<gpui::Div>,
    actions: &Rc<dyn CallActions>,
    press: &Press,
) -> gpui::Stateful<gpui::Div> {
    let (down, moved, up) = (Rc::clone(press), Rc::clone(press), Rc::clone(press));
    let actions = Rc::clone(actions);
    el.on_mouse_down(MouseButton::Left, move |ev, _, _| {
        down.set(Some(ev.position));
    })
    .on_mouse_move(move |ev, window, _| {
        let Some(from) = moved.get() else {
            return;
        };
        if ev.pressed_button != Some(MouseButton::Left) {
            moved.set(None);
            return;
        }
        let far = |d: Pixels| f32::from(d).abs() > DRAG;
        if (far(ev.position.x - from.x) || far(ev.position.y - from.y)) && !window.is_fullscreen() {
            moved.set(None);
            actions.start_move(window);
        }
    })
    .on_mouse_up(MouseButton::Left, move |_, _, _| up.set(None))
}

/// The options of a window without a title bar.
fn options(at: Size<Pixels>, least: (f32, f32), cx: &App) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, at, cx))),
        window_min_size: Some(size(px(least.0), px(least.1))),
        ..owncord_ui::chrome::window_options()
    }
}

/// Which window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Of {
    Video(VideoSource),
    Call,
}

/// A window that is open, or opens now (`None`).
type Slot = Option<AnyWindowHandle>;

/// Keeps the open windows as the call grid has them.
struct PopOuts {
    models: Entity<ViewModels>,
    actions: Rc<dyn CallActions>,
    preview: Entity<CameraPreview>,
    windows: HashMap<Of, Slot>,
    raised: u64,
    _subscriptions: Vec<Subscription>,
}

/// Opens and closes windows as the call grid says, for the app's lifetime.
pub(crate) fn init(
    models: &Entity<ViewModels>,
    actions: &Rc<dyn CallActions>,
    preview: &Entity<CameraPreview>,
    cx: &mut App,
) {
    let grid = models.read(cx).call_grid.clone();
    let outs = cx.new(|cx| PopOuts {
        models: models.clone(),
        actions: Rc::clone(actions),
        preview: preview.clone(),
        windows: HashMap::new(),
        raised: 0,
        _subscriptions: vec![cx.observe(&grid, |this: &mut PopOuts, _, cx| this.sync(cx))],
    });
    cx.on_window_closed(move |cx, id| {
        outs.update(cx, |o, cx| o.closed(id, cx));
    })
    .detach();
}

impl PopOuts {
    fn wanted(&self, cx: &App) -> Vec<Of> {
        let grid = self.models.read(cx).call_grid.read(cx);
        let call = grid.out().then_some(Of::Call);
        grid.pop_outs().map(Of::Video).chain(call).collect()
    }

    fn sync(&mut self, cx: &mut Context<Self>) {
        let wanted = self.wanted(cx);
        let over: Vec<Of> = (self.windows.iter())
            .filter(|(of, slot)| slot.is_some() && !wanted.contains(of))
            .map(|(of, _)| *of)
            .collect();
        for of in over {
            if let Some(window) = self.windows.remove(&of).flatten() {
                close(window, cx);
            }
        }
        for of in wanted {
            // One that still opens for an earlier ask is taken as it comes.
            if let Entry::Vacant(slot) = self.windows.entry(of) {
                slot.insert(None);
                self.open(of, cx);
            }
        }
        let raised = self.models.read(cx).call_grid.read(cx).raised();
        if std::mem::replace(&mut self.raised, raised) != raised
            && let Some(Some(window)) = self.windows.get(&Of::Call).copied()
        {
            cx.defer(move |cx| {
                window.update(cx, |_, w, _| w.activate_window()).ok();
            });
        }
    }

    fn open(&self, of: Of, cx: &mut Context<Self>) {
        let (models, actions) = (self.models.clone(), Rc::clone(&self.actions));
        let preview = self.preview.clone();
        let opened = match of {
            Of::Video(source) => {
                let shape = models.read(cx).call_grid.read(cx).shape(source);
                let at = size(px(WIDTH), px((WIDTH / shape).round()));
                let build = move |window: &mut Window, cx: &mut App| {
                    cx.new(|cx| PopOut::new(models, actions, source, window, cx))
                };
                handle(
                    owncord_ui::kit::open_window(options(at, MIN, cx), cx, build),
                    cx,
                )
            }
            Of::Call => {
                let ((w, h), least) = CALL;
                let build = move |window: &mut Window, cx: &mut App| {
                    cx.new(|cx| CallWindow::new(models, actions, preview, window, cx))
                };
                let options = options(size(px(w), px(h)), least, cx);
                handle(owncord_ui::kit::open_window(options, cx, build), cx)
            }
        };
        cx.spawn(async move |this, cx| {
            let window = opened.await;
            this.update(cx, |o, cx| o.opened(of, window, cx)).ok();
        })
        .detach();
    }

    /// The window of `of` is there, or could not be opened (`None`).
    fn opened(&mut self, of: Of, window: Slot, cx: &mut Context<Self>) {
        let window = window.filter(|w| {
            let id = w.window_id();
            cx.windows().iter().any(|w| w.window_id() == id)
        });
        let Some(window) = window else {
            self.windows.remove(&of);
            self.back(of, cx);
            return;
        };
        if self.wanted(cx).contains(&of) {
            self.windows.insert(of, Some(window));
        } else {
            // It went back meanwhile.
            self.windows.remove(&of);
            close(window, cx);
        }
    }

    /// A window closed; one of these closed by the user goes back.
    fn closed(&mut self, id: WindowId, cx: &mut Context<Self>) {
        let of = self
            .windows
            .iter()
            .find(|(_, w)| w.is_some_and(|w| w.window_id() == id))
            .map(|(of, _)| *of);
        if let Some(of) = of {
            self.windows.remove(&of);
            self.back(of, cx);
        }
    }

    fn back(&self, of: Of, cx: &mut Context<Self>) {
        let models = self.models.clone();
        match of {
            Of::Video(source) => {
                let grid = models.read(cx).call_grid.clone();
                grid.update(cx, |g, cx| {
                    if g.pop_out(source, false) {
                        cx.notify();
                    }
                });
            }
            Of::Call => models.update(cx, |m, cx| m.call_window_closed(cx)),
        }
    }
}

/// The handle of a window that opens; `None` when it did not.
fn handle<V: 'static>(
    opening: Task<gpui::Result<(AnyWindowHandle, Entity<V>)>>,
    cx: &App,
) -> Task<Slot> {
    cx.spawn(async move |_| opening.await.ok().map(|(window, _)| window))
}

fn close(window: AnyWindowHandle, cx: &mut App) {
    // It may be the one that handles an event now.
    cx.defer(move |cx| {
        window.update(cx, |_, w, _| w.remove_window()).ok();
    });
}

/// The voice shortcuts work in the call's own windows as in the main one.
fn voice_keys(content: gpui::Div, actions: &Rc<dyn CallActions>) -> gpui::Div {
    let (down, up, held) = (Rc::clone(actions), Rc::clone(actions), Rc::clone(actions));
    content
        .capture_key_down(move |event, _, cx| {
            if down.key_down(event, cx) {
                cx.stop_propagation();
            }
        })
        .capture_key_up(move |event, _, cx| up.key_up(Some(&event.keystroke.key), cx))
        .on_modifiers_changed(move |event, _, cx| {
            if !event.modifiers.control {
                held.key_up(None, cx);
            }
        })
}

/// Keys held when the window loses the focus go up unseen.
fn let_keys_go<V: 'static>(
    actions: &Rc<dyn CallActions>,
    window: &mut Window,
    cx: &mut Context<V>,
) -> Subscription {
    let actions = Rc::clone(actions);
    cx.observe_window_activation(window, move |_, window, cx| {
        if !window.is_window_active() {
            actions.key_up(None, cx);
        }
    })
}

/// One video in a window of its own: only the picture, and its buttons while
/// the pointer moves on it.
pub struct PopOut {
    models: Entity<ViewModels>,
    actions: Rc<dyn CallActions>,
    source: VideoSource,
    surface: Entity<Surface>,
    title: gpui::SharedString,
    controls: bool,
    idle: Option<Task<()>>,
    press: Press,
    /// It stays over other windows; `None` where that is not possible.
    above: Option<bool>,
    focus: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl PopOut {
    fn new(
        models: Entity<ViewModels>,
        actions: Rc<dyn CallActions>,
        source: VideoSource,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        request_client_decorations(window);
        let grid = models.read(cx).call_grid.clone();
        // The window closes with the call, so the session is this one's.
        let session = grid.read(cx).place().map(|p| p.0);
        let view = match session {
            Some(session) => actions.videos().open(session, source),
            None => actions.videos().preview(),
        };
        let own = grid.read(cx).own(source) && source.kind == VideoKind::Camera;
        let surface = if own {
            open_own(view, &models, window, cx)
        } else {
            open(view, window, cx)
        };
        let shapes = grid.clone();
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let above = actions.can_keep_above(window).then_some(false);
        let keys = let_keys_go(&actions, window, cx);
        let mut this = Self {
            _subscriptions: vec![
                keys,
                cx.observe_in(&grid, window, |this, _, window, cx| {
                    this.name_window(window, cx);
                    cx.notify();
                }),
                cx.observe(&surface, |_, _, cx| cx.notify()),
                cx.subscribe(&surface, move |_, _, shape: &Shape, cx| {
                    shapes.update(cx, |g, cx| {
                        if g.set_shape(source, shape.0, shape.1) {
                            cx.notify();
                        }
                    });
                }),
            ],
            models,
            actions,
            source,
            surface,
            title: Default::default(),
            controls: false,
            idle: None,
            press: Press::default(),
            above,
            focus,
        };
        this.name_window(window, cx);
        this
    }

    fn name_window(&mut self, window: &mut Window, cx: &App) {
        let grid = self.models.read(cx).call_grid.read(cx);
        let title = Text::new(Key::CallWindowTitle)
            .arg("name", shown_name(grid.person(self.source.user)))
            .resolve();
        if title != self.title {
            window.set_window_title(&title);
            self.title = title;
        }
    }

    /// Whether the buttons show.
    pub fn controls_shown(&self) -> bool {
        self.controls
    }

    fn pointer_moved(&mut self, cx: &mut Context<Self>) {
        if !std::mem::replace(&mut self.controls, true) {
            cx.notify();
        }
        self.idle = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(CONTROLS_IDLE).await;
            this.update(cx, |this, cx| {
                this.controls = false;
                cx.notify();
            })
            .ok();
        }));
    }

    fn pointer_left(&mut self, cx: &mut Context<Self>) {
        self.idle = None;
        if std::mem::replace(&mut self.controls, false) {
            cx.notify();
        }
    }

    /// The name on the left, the window's buttons on the right.
    fn header(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = *Theme::of(cx);
        let grid = self.models.read(cx).call_grid.read(cx);
        let name = shown_name(grid.person(self.source.user));
        let full = window.is_fullscreen();
        let (glyph, label) = if full {
            (IconName::Minimize, Key::CallExitFullScreen)
        } else {
            (IconName::Maximize, Key::CallFullScreen)
        };
        let me = cx.entity().downgrade();
        let shade = linear_gradient(
            180.,
            linear_color_stop(black().opacity(0.75), 0.),
            linear_color_stop(black().opacity(0.), 1.),
        );
        div()
            .debug_selector(|| "pop-out-header".into())
            .absolute()
            .top_0()
            .left_0()
            .w_full()
            .h(px(56.))
            .bg(shade)
            .px(px(10.))
            .pt(px(8.))
            .flex()
            .items_start()
            .gap(px(6.))
            .text_size(t.text.md)
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_color(gpui::white())
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .h(px(24.))
                    .child(div().min_w_0().truncate().child(name))
                    .when(self.source.kind == VideoKind::Screen, |d| {
                        d.child(live_badge(cx))
                    }),
            )
            .when_some(self.above.filter(|_| !full), |d, above| {
                let (glyph, label) = if above {
                    (IconName::PinOff, Key::CallKeepAboveOff)
                } else {
                    (IconName::Pin, Key::CallKeepAbove)
                };
                d.child(button("pop-out-above", glyph, label, move |window, cx| {
                    me.update(cx, |v, cx| {
                        if v.actions.keep_above(window, !above) {
                            v.above = Some(!above);
                            cx.notify();
                        }
                    })
                    .ok();
                }))
            })
            .child(button("pop-out-full", glyph, label, |window, _| {
                window.toggle_fullscreen();
            }))
            .child(button(
                "pop-out-close",
                IconName::X,
                Key::CallCloseWindow,
                |window, _| window.remove_window(),
            ))
    }
}

/// A button over the picture.
fn button(
    id: &'static str,
    glyph: IconName,
    label: Key,
    f: impl Fn(&mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .debug_selector(move || id.into())
        .flex_none()
        .top_bar_control()
        .child(
            Button::icon(id, glyph, Text::new(label))
                .small()
                .on_click(f),
        )
}

impl Render for PopOut {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *Theme::of(cx);
        let header = self.controls.then(|| self.header(window, cx));
        let refused = self.surface.read(cx).state() == VideoState::Refused;
        let picture = div()
            .id("pop-out")
            .debug_selector(|| "pop-out".into())
            .key_context(POP_OUT_CONTEXT)
            .track_focus(&self.focus)
            .on_action(|_: &ToggleFullScreen, window, _| window.toggle_fullscreen())
            .on_key_down(|ev, window, cx| {
                if ev.keystroke.key == "escape" && window.is_fullscreen() {
                    window.toggle_fullscreen();
                    cx.stop_propagation();
                }
            })
            .on_click(|ev: &ClickEvent, window, _| {
                if ev.click_count() == 2 {
                    window.toggle_fullscreen();
                }
            })
            .on_mouse_move(cx.listener(|this, _, _, cx| this.pointer_moved(cx)))
            .on_hover(cx.listener(|this, on: &bool, _, cx| {
                if !*on {
                    this.pointer_left(cx);
                }
            }))
            .relative()
            .size_full()
            .bg(black())
            .child(self.surface.clone())
            .when(refused, |d| {
                d.child(
                    div()
                        .absolute()
                        .inset_0()
                        .p(t.space.s4)
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_center()
                        .text_size(t.text.sm)
                        .text_color(gpui::white())
                        .child(Text::new(Key::CallRefused).resolve()),
                )
            })
            .children(header);
        let content = div()
            .size_full()
            .child(movable(picture, &self.actions, &self.press));
        window_frame().child(voice_keys(content, &self.actions))
    }
}

/// The whole call in a window of its own.
struct CallWindow {
    view: Entity<CallView>,
    actions: Rc<dyn CallActions>,
    /// Keys reach this window before anything in it has been clicked.
    focus: FocusHandle,
    title: gpui::SharedString,
    _subscriptions: [Subscription; 2],
}

impl CallWindow {
    fn new(
        models: Entity<ViewModels>,
        actions: Rc<dyn CallActions>,
        preview: Entity<CameraPreview>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        request_client_decorations(window);
        let voice = models.read(cx).voice.clone();
        let at = PreviewPlace::CallWindow;
        let named = cx.observe_in(&voice, window, |this: &mut Self, voice, window, cx| {
            this.name_window(voice.read(cx).channel_name().as_deref(), window);
        });
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let mut this = Self {
            focus,
            _subscriptions: [named, let_keys_go(&actions, window, cx)],
            actions: Rc::clone(&actions),
            view: cx.new(|cx| CallView::new(models, actions, preview, at, window, cx)),
            title: Default::default(),
        };
        let name = voice.read(cx).channel_name();
        this.name_window(name.as_deref(), window);
        this
    }

    fn name_window(&mut self, channel: Option<&str>, window: &mut Window) {
        let title = Text::new(Key::CallWindowTitle)
            .arg("name", channel.unwrap_or_default().to_owned())
            .resolve();
        if channel.is_some() && title != self.title {
            window.set_window_title(&title);
            self.title = title;
        }
    }
}

impl Render for CallWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = div()
            .debug_selector(|| "call-window".into())
            .track_focus(&self.focus)
            .size_full()
            .bg(Theme::of(cx).colors.bg_primary)
            .child(self.view.clone());
        window_frame().child(voice_keys(content, &self.actions))
    }
}
