//! A click on one of the app's own notices.

use std::time::Duration;

use gpui::{App, Entity, Subscription};
use owncord_client::platform::NoticeTarget;
use owncord_viewmodel::{Navigator, ViewModels};

use crate::desktop::links::jump;
use crate::window::main::main_window;

/// How long a notice click waits for the settings window to close.
const AFTER_SETTINGS: Duration = Duration::from_secs(60);

/// The notice click waiting for the settings window to close.
struct AfterSettings {
    _watch: Option<Subscription>,
}

impl gpui::Global for AfterSettings {}

/// Another server's settings may hold unsaved edits of this one: they close
/// first, asking as usual, and only then does the server change.
fn open_after_settings(
    target: NoticeTarget,
    models: Entity<ViewModels>,
    navigator: &Entity<Navigator>,
    cx: &mut App,
) {
    let asked = cx.background_executor().now();
    let watch = cx.observe(navigator, move |navigator, cx| {
        if navigator.read(cx).settings().is_some() {
            return;
        }
        cx.set_global(AfterSettings { _watch: None });
        if cx.background_executor().now().duration_since(asked) < AFTER_SETTINGS {
            open_notice(&target, &models, cx);
        }
    });
    cx.set_global(AfterSettings {
        _watch: Some(watch),
    });
    navigator.update(cx, |n, cx| {
        n.request_close_settings();
        cx.notify();
    });
}

/// A click on one of the app's own notices: shows its server, channel and
/// message. Unlike a link, which anyone can write, it may switch servers.
pub(super) fn open_notice(target: &NoticeTarget, models: &Entity<ViewModels>, cx: &mut App) {
    let NoticeTarget {
        session, channel, ..
    } = *target;
    let m = models.read(cx);
    let signed_in = (m.servers.read(cx).entries().iter()).any(|e| e.session == Some(session));
    let known = m
        .tree_of(session, cx)
        .is_some_and(|t| t.channel(channel).is_some())
        || m.direct.read(cx).is_dm(session, channel);
    if !signed_in || !known {
        tracing::info!("a notice names a conversation that is gone");
        return;
    }
    let navigator = m.navigator.clone();
    // Without a window the settings page holds nothing to ask about.
    let window_open = main_window(cx).is_some();
    let held = window_open && {
        let n = navigator.read(cx);
        n.settings().is_some() && n.session() != Some(session)
    };
    if held {
        open_after_settings(target.clone(), models.clone(), &navigator, cx);
        return;
    }
    navigator.update(cx, |n, cx| {
        let in_popup = n.session() == Some(session) && n.open_dm() == Some(channel);
        let moved = !in_popup && {
            let opened = n.open_channel(session, channel);
            // A call may have had this channel's chat turned off.
            n.set_chat_hidden(false) || opened
        };
        let uncovered = if window_open {
            n.request_close_settings()
        } else {
            n.close_settings()
        };
        if moved || uncovered {
            cx.notify();
        }
    });
    if let Some(message) = target.message {
        jump(session, channel, message, cx);
    }
}
