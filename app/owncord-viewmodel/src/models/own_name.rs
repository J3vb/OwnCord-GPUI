//! What the user is called on a server.

use std::sync::Arc;

use gpui::App;

use super::ViewModels;
use crate::servers::list::ServerEntry;

impl ViewModels {
    /// What the signed-in user of `server` is called there now: the name in
    /// its member list, or the one from the sign-in until that list comes.
    pub fn own_name(&self, server: &ServerEntry, cx: &App) -> Option<Arc<str>> {
        let member = (server.session.zip(server.user))
            .and_then(|(session, me)| self.members_of(session, cx)?.member(me));
        member.map_or_else(|| server.user_name.clone(), |m| Some(m.name.clone()))
    }
}
