//! Asks for the right to notify once the user signed in, so the first DM does
//! not arrive at a phone that shows nothing. Never again: "Don't Allow" is the
//! user's answer, and Settings > Notifications has its own Allow button.
//!
//! Follows J3vb/OwnCord (AGPL-3.0),
//! `Client/src/features/unread-badge/permissionAsk.ts`. That one keeps a mark
//! that it asked; an iPhone keeps it itself (D-723).

use gpui::{App, Entity};
use owncord_viewmodel::ViewModels;

/// Runs `ask` off the UI thread, once, when a server is signed in.
pub fn ask_after_sign_in(
    models: &Entity<ViewModels>,
    ask: impl FnOnce() + Send + 'static,
    cx: &mut App,
) {
    let servers = models.read(cx).servers.clone();
    let mut ask = Some(ask);
    cx.observe(&servers, move |servers, cx| {
        let signed_in = (servers.read(cx).entries().iter()).any(|e| e.session.is_some());
        if let Some(ask) = signed_in.then(|| ask.take()).flatten() {
            cx.background_executor()
                .spawn(async move { ask() })
                .detach();
        }
    })
    .detach();
}
