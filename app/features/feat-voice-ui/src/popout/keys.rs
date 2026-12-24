//! The keyboard in the call's own windows.

use std::rc::Rc;

use gpui::{Context, InteractiveElement as _, Subscription, Window};

use crate::actions::CallActions;

/// The voice shortcuts work in the call's own windows as in the main one.
pub(super) fn voice_keys(content: gpui::Div, actions: &Rc<dyn CallActions>) -> gpui::Div {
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
pub(super) fn let_keys_go<V: 'static>(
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
