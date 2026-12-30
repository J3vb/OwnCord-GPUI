//! Binding an action's keys anew, for the keys the user picks.

use std::rc::Rc;

use gpui::{Action, App, KeyBinding, KeyBindingContextPredicate};

/// A binding of a keystroke put together at run time; `None` for one GPUI
/// cannot read.
pub fn binding(
    keystroke: &str,
    action: impl Action,
    context: Option<&str>,
    cx: &App,
) -> Option<KeyBinding> {
    let context = match context {
        Some(context) => Some(Rc::new(KeyBindingContextPredicate::parse(context).ok()?)),
        None => None,
    };
    KeyBinding::load(keystroke, Box::new(action), context, false, None, cx).ok()
}

/// Binds `bindings` in place of every binding of the actions `names`; all
/// other bindings stay.
pub fn rebind(names: &[&str], bindings: Vec<KeyBinding>, cx: &mut App) {
    let kept: Vec<KeyBinding> = {
        let keymap = cx.key_bindings();
        let keymap = keymap.borrow();
        let others = keymap
            .bindings()
            .filter(|b| !names.contains(&b.action().name()));
        others.cloned().collect()
    };
    cx.clear_key_bindings();
    cx.bind_keys(kept.into_iter().chain(bindings));
}
