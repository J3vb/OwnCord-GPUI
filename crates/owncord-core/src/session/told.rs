//! What the screen was told of that only a change of its own takes away
//! again. After a frame that panicked the state no longer knows that these
//! were there.

use crate::delta::{DeltaGroup, DeltaKind};
use crate::rows::{ChannelRow, DmRow};
use crate::state::DomainState;
use owncord_proto::ChannelId;
use std::collections::BTreeSet;
use std::sync::Arc;

/// The channels, DMs and typing that the screen may show.
#[derive(Debug, Clone, Default)]
pub(super) struct Told {
    channels: Arc<[Arc<ChannelRow>]>,
    dms: Arc<[Arc<DmRow>]>,
    typing: BTreeSet<ChannelId>,
}

impl Told {
    /// What it is once `group` arrived, `None` when that changes nothing.
    pub(super) fn after(&self, group: &DeltaGroup) -> Option<Self> {
        let mut next: Option<Self> = None;
        for delta in &group.deltas {
            match &delta.kind {
                DeltaKind::ChannelTreeChanged { channels } => {
                    next.get_or_insert_with(|| self.clone()).channels = Arc::clone(channels);
                }
                DeltaKind::DmsChanged { dms } => {
                    next.get_or_insert_with(|| self.clone()).dms = Arc::clone(dms);
                }
                DeltaKind::TypingChanged { channel, users } => {
                    let typing = &mut next.get_or_insert_with(|| self.clone()).typing;
                    if users.is_empty() {
                        typing.remove(channel);
                    } else {
                        typing.insert(*channel);
                    }
                }
                _ => {}
            }
        }
        next
    }

    /// Takes away what `now` does not have. Nobody types in it: a new
    /// connection starts so.
    pub(super) fn leftovers(&self, now: &DomainState) -> Vec<DeltaKind> {
        let channels = self.channels.iter().map(|c| c.id);
        let ids = channels.chain(self.dms.iter().map(|d| d.id));
        let gone = ids.filter(|id| !now.has_conversation(*id));
        let gone = gone.map(|channel| DeltaKind::ChannelRemoved { channel });
        let typing = self.typing.iter().map(|c| DeltaKind::TypingChanged {
            channel: *c,
            users: Arc::default(),
        });
        gone.chain(typing).collect()
    }
}
