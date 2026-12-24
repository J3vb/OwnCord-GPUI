//! The member changes that reach past the member list.

use super::*;
use crate::delta::DeltaKind;
use crate::rows::clean_name;
use owncord_proto::UserId;
use owncord_text::is_blank;
use std::sync::Arc;

impl DomainState {
    /// `member_ban`, `user_update` and the like go through
    /// [`DomainState::members_mut`]; a `user_update` of the signed-in user
    /// also renames their echoes.
    pub fn apply_user_update(&mut self, u: &owncord_proto::payloads::UserUpdate) -> Vec<DeltaKind> {
        let mut out = self.members.apply_user_update(u);
        if self.dms.user_update(u) {
            out.push(DeltaKind::DmsChanged {
                dms: self.dms.list(),
            });
        }
        if let Some(me) = self.me.as_mut()
            && me.id == u.user_id
        {
            // From the frame itself: the member list may not hold the
            // signed-in user (an empty or older `ready`).
            me.name = match &u.display_name {
                Some(Some(n)) if !is_blank(&clean_name(n)) => clean_name(n),
                Some(_) => clean_name(&u.username),
                None => self
                    .members
                    .get(u.user_id)
                    .map_or_else(|| Arc::clone(&me.name), |r| Arc::clone(&r.name)),
            };
        }
        out
    }

    /// `member_ban`: the member leaves and stops typing.
    pub fn apply_ban(&mut self, user: UserId) -> Vec<DeltaKind> {
        let mut out = self.typing.user_gone(user);
        out.extend(self.members.apply_ban(user));
        out
    }
}
