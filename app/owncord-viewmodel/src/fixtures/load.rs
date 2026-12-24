//! Puts the sample session into the view models.

use crate::fixtures::shows;
use gpui::{App, Entity};
use owncord_client::types::{AttemptId, ConnectionState, InboxState, SessionId};

use super::direct::inbox;
use super::{ready, user};
use crate::models::ViewModels;

/// Applies the sample to `models`, signed in as `owl` (user 1) on
/// `chat.example:8443`, with three people in Lounge, and shows it.
pub fn load(models: &Entity<ViewModels>, session: SessionId, count: usize, cx: &mut App) {
    shows(session);
    models.update(cx, |m, cx| {
        m.servers.update(cx, |s, _| {
            s.signed_in("chat.example:8443", "chat.example:8443", session);
            s.set_user_name(session, "owl");
            s.set_user(session, user(1));
            s.set_state(
                session,
                &ConnectionState::Connected {
                    attempt: AttemptId(1),
                    restart_at: None,
                },
            );
        });
        m.navigator.update(cx, |n, _| {
            n.open_server(session);
        });
        m.apply_group(ready(session, count), cx);
        m.apply_group(inbox(session, InboxState::Ready), cx);
        m.servers.update(cx, |_, cx| cx.notify());
        m.navigator.update(cx, |_, cx| cx.notify());
    });
}
