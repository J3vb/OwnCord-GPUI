//! A click on one of the app's own notices.

use std::time::Duration;

use gpui::{App, Entity, Subscription};
use owncord_client::platform::NoticeTarget;
use owncord_viewmodel::{Navigator, ViewModels};

use crate::desktop::links::jump;
use crate::window::main::main_window;

/// How long a notice click waits for the settings window to close.
const AFTER_SETTINGS: Duration = Duration::from_secs(60);

/// The notice or link waiting for the settings window to close.
pub(super) struct AfterSettings {
    pub(super) _watch: Option<Subscription>,
}

impl gpui::Global for AfterSettings {}

/// Runs `open`, which leads to another place than the one the open settings
/// may hold unsaved edits of: they close first, asking as usual.
pub(super) fn open_after_settings(
    navigator: &Entity<Navigator>,
    open: impl Fn(&mut App) + 'static,
    cx: &mut App,
) {
    let asked = cx.background_executor().now();
    let watch = cx.observe(navigator, move |navigator, cx| {
        if navigator.read(cx).settings().is_some() {
            return;
        }
        cx.set_global(AfterSettings { _watch: None });
        if cx.background_executor().now().duration_since(asked) < AFTER_SETTINGS {
            open(cx);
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

/// The settings go off what a notice or link opened. Without a window they
/// have nothing to ask about. Returns whether anything changed.
pub(crate) fn uncover(navigator: &mut Navigator, window_open: bool) -> bool {
    if window_open {
        navigator.request_close_settings()
    } else {
        navigator.close_settings()
    }
}

/// A click on one of the app's own notices: shows its server, channel and
/// message. Unlike a link, which anyone can write, it may switch servers.
pub(super) fn open_notice(target: &NoticeTarget, models: &Entity<ViewModels>, cx: &mut App) {
    let NoticeTarget {
        session, channel, ..
    } = *target;
    let m = models.read(cx);
    let signed_in = m.servers.read(cx).entry(session).is_some();
    if !signed_in || !m.knows_conversation(session, channel, cx) {
        tracing::info!("a notice names a conversation that is gone");
        return;
    }
    let navigator = m.navigator.clone();
    let window_open = main_window(cx).is_some();
    let held = window_open && {
        let n = navigator.read(cx);
        n.settings().is_some() && n.session() != Some(session)
    };
    if held {
        let (target, models) = (target.clone(), models.clone());
        open_after_settings(&navigator, move |cx| open_notice(&target, &models, cx), cx);
        return;
    }
    navigator.update(cx, |n, cx| {
        let in_popup = n.session() == Some(session) && n.open_dm() == Some(channel);
        let moved = !in_popup && {
            let opened = n.open_channel(session, channel);
            // A call may have had this channel's chat turned off.
            n.set_chat_hidden(false) || opened
        };
        if uncover(n, window_open) || moved {
            cx.notify();
        }
    });
    if let Some(message) = target.message {
        jump(session, channel, message, cx);
    }
}
