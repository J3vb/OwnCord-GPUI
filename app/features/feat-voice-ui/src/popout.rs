//! Windows of their own (UI-71): one video, or the whole call. The view
//! models' `CallGrid` says what is popped out; [`init`] opens and closes the
//! windows for it. A window the user closes brings its video or call back.

mod call;
mod video;

use std::cell::Cell;
use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::rc::Rc;

use gpui::{
    AnyWindowHandle, App, AppContext as _, Bounds, Context, Entity, InteractiveElement as _,
    MouseButton, Pixels, Point, Size, Subscription, Task, Window, WindowBounds, WindowId,
    WindowOptions, px, size,
};
use owncord_client::types::VideoSource;
use owncord_viewmodel::ViewModels;

use crate::Own;
use crate::actions::CallActions;
use call::CallWindow;
pub use video::PopOut;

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
    own: Own,
    windows: HashMap<Of, Slot>,
    raised: u64,
    _subscriptions: Vec<Subscription>,
}

/// Opens and closes windows as the call grid says, for the app's lifetime.
pub(crate) fn init(
    models: &Entity<ViewModels>,
    actions: &Rc<dyn CallActions>,
    own: &Own,
    cx: &mut App,
) {
    let grid = models.read(cx).call_grid.clone();
    let outs = cx.new(|cx| PopOuts {
        models: models.clone(),
        actions: Rc::clone(actions),
        own: own.clone(),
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
        let own = self.own.clone();
        let opened = match of {
            Of::Video(source) => {
                let shape = models.read(cx).call_grid.read(cx).shape(source);
                let at = size(px(WIDTH), px((WIDTH / shape).round()));
                let build = move |window: &mut Window, cx: &mut App| {
                    cx.new(|cx| PopOut::new(models, actions, source, own.music, window, cx))
                };
                handle(
                    owncord_ui::kit::open_window(options(at, MIN, cx), cx, build),
                    cx,
                )
            }
            Of::Call => {
                let ((w, h), least) = CALL;
                let build = move |window: &mut Window, cx: &mut App| {
                    cx.new(|cx| CallWindow::new(models, actions, own, window, cx))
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

/// Calls `f` on Tab in `window`, which brings the buttons over a picture.
pub(crate) fn on_tab<V: 'static>(
    window: &Window,
    cx: &mut Context<V>,
    mut f: impl FnMut(&mut V, &mut Context<V>) + 'static,
) -> Subscription {
    let here = window.window_handle().window_id();
    // The observers hear the keys of every window.
    cx.observe_keystrokes(move |this, ev, window, cx| {
        if ev.keystroke.key == "tab" && window.window_handle().window_id() == here {
            f(this, cx);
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
