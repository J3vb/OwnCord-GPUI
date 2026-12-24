//! All of the state as changes for the screen, whatever it was told before.

use super::DomainState;
use crate::delta::{DeltaKind, Rev};

impl DomainState {
    /// Every list, counter and open window in full. The changes of a frame
    /// that panicked reached the state and not the screen, and a `ready`
    /// tells only what differs from the state.
    pub fn everything(&self, rev: Rev) -> Vec<DeltaKind> {
        let mut out = vec![
            DeltaKind::ChannelTreeChanged {
                channels: self.channel_tree(),
            },
            self.members.snapshot(),
            DeltaKind::RolesChanged {
                roles: self.members.roles().clone(),
            },
            DeltaKind::TimeoutsChanged {
                timeouts: self.members.timeouts().clone(),
            },
            DeltaKind::PoliciesChanged {
                policies: self.server.policies(),
            },
            DeltaKind::SidebarPinsChanged {
                channels: self.server.sidebar_pins(),
            },
            DeltaKind::CategoriesChanged {
                categories: self.server.categories(),
            },
            DeltaKind::EmojiChanged {
                emoji: self.server.emoji(),
            },
            DeltaKind::StickersChanged {
                stickers: self.server.stickers(),
            },
            DeltaKind::DmsChanged {
                dms: self.dms.list(),
            },
            DeltaKind::DmRequestsChanged {
                requests: self.requests.list(),
            },
            DeltaKind::BlocksChanged {
                users: self.blocks.list(),
            },
            self.voice_roster_changed(),
        ];
        out.extend(self.threads.changed());
        out.extend(self.read.everything());
        let windows = self.windows.keys();
        out.extend(windows.flat_map(|w| self.snapshot_with_edges(*w, rev)));
        out
    }
}
