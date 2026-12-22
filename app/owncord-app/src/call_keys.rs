//! The keys of a call that rings: Ctrl+Enter accepts it, wherever the focus
//! is, and Escape declines it once nothing else had a use for that key: it
//! closes a menu, a popup or a panel first. Neither works under a dialog or
//! the settings. After J3vb/OwnCord (AGPL-3.0)
//! `Client/src/features/settings/GlobalKeybinds.ts`.

use feat_chat::CallCard;
use gpui::{App, Entity, Global, KeyDownEvent, KeystrokeEvent, Subscription};
use owncord_ui::overlay::OVERLAY_CONTEXT;
use owncord_viewmodel::{RouteKind, ViewModels};

struct CallKeys {
    card: Entity<CallCard>,
    models: Entity<ViewModels>,
    /// Ctrl+Enter accepted a call and is still down: its repeats must not
    /// send the message in the composer.
    enter_down: bool,
    /// Escape is down: X11 sends a held key as new presses (G-661), and the
    /// one that closed a popup must not go on to decline.
    escape_down: bool,
    /// The press of Escape being handled is such a repeat, or came while a
    /// dialog was open.
    escape_taken: bool,
}

impl Global for CallKeys {}

/// Starts the keys for `card`. Keep what it returns for the app's lifetime.
pub fn start(card: Entity<CallCard>, models: Entity<ViewModels>, cx: &mut App) -> Subscription {
    cx.set_global(CallKeys {
        card,
        models,
        enter_down: false,
        escape_down: false,
        escape_taken: false,
    });
    // Before every key binding: the composer sends on Ctrl+Enter.
    cx.intercept_keystrokes(|event, _, cx| {
        if accept(event, cx) {
            cx.stop_propagation();
        }
    })
}

/// Whether a dialog has the focus, or the settings are open.
fn covered(event: &KeystrokeEvent, cx: &App) -> bool {
    let models = &cx.global::<CallKeys>().models;
    models.read(cx).navigator.read(cx).settings().is_some()
        || (event.context_stack.iter()).any(|c| c.contains(OVERLAY_CONTEXT))
}

fn accept(event: &KeystrokeEvent, cx: &mut App) -> bool {
    let (key, m) = (event.keystroke.key.as_str(), event.keystroke.modifiers);
    if key == "escape" {
        let covered = covered(event, cx);
        let keys = cx.global_mut::<CallKeys>();
        keys.escape_taken = covered || keys.escape_down;
        keys.escape_down = true;
        return false;
    }
    if key != "enter" || !(m.control || m.platform) || m.shift || m.alt {
        return false;
    }
    let keys = cx.global::<CallKeys>();
    if keys.enter_down {
        return true;
    }
    let card = keys.card.clone();
    if card.read(cx).ringing(cx).is_none() || covered(event, cx) {
        return false;
    }
    cx.global_mut::<CallKeys>().enter_down = true;
    card.update(cx, |card, cx| card.accept(cx));
    true
}

/// A key press nothing in the window had a use for. Returns whether it
/// declined a call.
pub fn key_down(event: &KeyDownEvent, cx: &mut App) -> bool {
    let Some(keys) = cx.try_global::<CallKeys>() else {
        return false;
    };
    if event.keystroke.key != "escape"
        || event.keystroke.modifiers.modified()
        || event.is_held
        || keys.escape_taken
    {
        return false;
    }
    let (card, models) = (keys.card.clone(), keys.models.clone());
    let shown = models.read(cx).navigator.read(cx).main().kind();
    // A sign-in form has its own use for the key.
    if shown != RouteKind::Server || card.read(cx).ringing(cx).is_none() {
        return false;
    }
    card.update(cx, |card, cx| card.decline(cx));
    true
}

/// `key` is up again, or every key (`None`): the window lost the keyboard.
pub fn key_up(key: Option<&str>, cx: &mut App) {
    if cx.try_global::<CallKeys>().is_none() {
        return;
    }
    let keys = cx.global_mut::<CallKeys>();
    if key.is_none_or(|k| k == "enter") {
        keys.enter_down = false;
    }
    if key.is_none_or(|k| k == "escape") {
        keys.escape_down = false;
    }
}
