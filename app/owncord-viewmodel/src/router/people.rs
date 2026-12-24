//! Who is on a server, in the models that name them.

use std::sync::Arc;

use gpui::App;
use owncord_client::types::{Delta, SessionId};

use super::ViewModels;

/// What a change of a server's members means for the screens.
pub(super) struct MembersShown {
    /// The member list on screen follows it.
    pub(super) list: bool,
    /// So do the people in the call.
    pub(super) voice: bool,
}

impl ViewModels {
    /// Hands a change of the members of `session` to the list that shows
    /// them, or keeps it for when the server is shown.
    pub(super) fn members_changed(
        &mut self,
        session: SessionId,
        delta: &Delta,
        cx: &mut App,
    ) -> MembersShown {
        if self.holds(session) {
            let list = self.shown_members.update(cx, |m, _| m.apply_later(delta));
            return MembersShown { list, voice: list };
        }
        // Regrouped when the server is shown.
        let rest = self.rest.entry(session).or_default();
        let changed = rest.members.apply_later(delta);
        // The call view names these people.
        let voice = changed && (self.voice.read(cx).place()).is_some_and(|p| p.0 == session);
        MembersShown { list: false, voice }
    }

    /// Names the user of `session` as their row in the member list does: what
    /// the sign-in said is only right until they change it, here or on
    /// another device.
    pub(super) fn follow_own_name(&self, session: SessionId, cx: &mut App) {
        let me = self.servers.read(cx).user(session);
        let row = me.and_then(|me| self.members_of(session, cx)?.member(me));
        let Some(name) = row.map(|m| Arc::clone(&m.name)) else {
            return;
        };
        self.servers.update(cx, |s, cx| {
            if s.set_user_name(session, &name) {
                cx.notify();
            }
        });
    }

    /// The session of the server `key` the user is signed in on; `None` when
    /// it ended for good and only its tab is left.
    pub fn signed_in_to(&self, key: &str, cx: &App) -> Option<SessionId> {
        let session = self.session_of(key, cx)?;
        let ended = self.servers.read(cx).entry(session)?.ended.is_some();
        (!ended).then_some(session)
    }
}
