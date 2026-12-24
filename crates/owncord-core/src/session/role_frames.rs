//! Dispatch of the frames about roles and who holds them, and what follows
//! from them for the category list. The server gives that list to whoever
//! manages the channels, with `ready` and after each change of it. Nobody
//! who is made a manager in between is sent it, so it is read then.

use std::sync::Arc;

use owncord_proto::payloads::{MemberUpdate, MemberUpdateBatch, RolesUpdate, WireCategory};
use owncord_proto::{DecodeError, Envelope, ServerMsgType};

use super::server_frames::with_retries;
use super::{DmDone, Task, decode};
use crate::error::ApiError;

/// The rights that let a member manage the channels: `MANAGE_CHANNELS` and
/// `ADMINISTRATOR`.
const MANAGES_CHANNELS: u64 = 0x0002_0000 | 0x4000_0000;

/// Whether [`Task::dispatch_role_frame`] reduces `kind`.
pub(super) fn handles(kind: ServerMsgType) -> bool {
    matches!(
        kind,
        ServerMsgType::MemberUpdate | ServerMsgType::MemberUpdateBatch | ServerMsgType::RolesUpdate
    )
}

impl Task {
    /// One frame for which [`handles`] holds.
    pub(super) fn dispatch_role_frame(
        &mut self,
        kind: ServerMsgType,
        env: &Envelope<'_>,
    ) -> Result<(), DecodeError> {
        let members = self.domain.members_mut();
        let d = match kind {
            ServerMsgType::RolesUpdate => {
                let r: RolesUpdate = decode(env)?;
                members.set_roles(&r.roles)
            }
            ServerMsgType::MemberUpdateBatch => {
                let b: MemberUpdateBatch = decode(env)?;
                members.apply_role_updates(&b.members)
            }
            _ => {
                let u: MemberUpdate = decode(env)?;
                members.apply_role_updates(&[u])
            }
        };
        self.emit(d);
        match (self.manages_channels(), self.has_categories()) {
            (true, false) => self.read_categories(),
            (false, true) => {
                let d = self.domain.server_mut().apply_categories(&[]);
                self.emit(d);
            }
            _ => {}
        }
        Ok(())
    }

    fn manages_channels(&self) -> bool {
        let members = self.domain.members();
        let me = self.domain.me().and_then(|me| members.get(me.id));
        me.is_some_and(|me| {
            (members.roles().iter())
                .filter(|r| me.role_ids.contains(&r.id))
                .any(|r| r.permissions & MANAGES_CHANNELS != 0)
        })
    }

    fn has_categories(&self) -> bool {
        !self.domain.server().categories().is_empty()
    }

    fn read_categories(&mut self) {
        let source = Arc::clone(&self.channels_source);
        let tx = self.dm_tx.clone();
        self.aux.spawn(async move {
            let list = with_retries(|| source.categories()).await;
            let _ = tx.send(DmDone::CategoriesRead(list)).await;
        });
    }

    /// The list arrived. One a frame brought meanwhile is newer.
    pub(super) fn finish_categories(&mut self, list: Result<Vec<WireCategory>, ApiError>) {
        match list {
            Ok(list) if self.manages_channels() && !self.has_categories() => {
                let d = self.domain.server_mut().apply_categories(&list);
                self.emit(d);
            }
            Ok(_) => {}
            Err(e) => tracing::debug!(error = %e, "the categories were not read"),
        }
    }
}
