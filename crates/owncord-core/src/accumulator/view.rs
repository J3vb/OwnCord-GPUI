//! The reference applier: what a view holds after the deltas it was given.

use crate::delta::{DeltaGroup, DeltaKind, HistoryEdge, JumpLanding, WindowKey};
use crate::rows::{
    CategoryRow, ChannelRow, EmojiRow, MemberRow, MemberTimeout, MessageKey, MessageRow,
    PresenceRow, RoleRow, ServerPolicies, StickerRow, UnreadRow,
};
use owncord_proto::{ChannelId, SessionId};
use std::collections::BTreeMap;
use std::sync::Arc;

/// The reference applier: how a view model applies deltas. View models in
/// `owncord-viewmodel` must give the same result; tests use this to check
/// what the UI would show (merged against unmerged, edge case 1).
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct DeltaView {
    /// Rows per window, in display order.
    pub windows: BTreeMap<WindowKey, Vec<Arc<MessageRow>>>,
    /// Stale flags per window.
    pub stale: BTreeMap<WindowKey, bool>,
    /// History edges per window: (older, newer).
    pub history: BTreeMap<WindowKey, (HistoryEdge, HistoryEdge)>,
    /// The last jump answered per window.
    pub jumps: BTreeMap<WindowKey, (owncord_proto::MessageId, JumpLanding)>,
    /// The channel tree.
    pub channels: Vec<Arc<ChannelRow>>,
    /// Members.
    pub members: BTreeMap<owncord_proto::UserId, Arc<MemberRow>>,
    /// Presence per user.
    pub presence: BTreeMap<owncord_proto::UserId, Arc<PresenceRow>>,
    /// The role list.
    pub roles: Vec<Arc<RoleRow>>,
    /// The timeout list.
    pub timeouts: Vec<MemberTimeout>,
    /// Unread counters per channel.
    pub unread: BTreeMap<ChannelId, UnreadRow>,
    /// Typing per channel.
    pub typing: BTreeMap<ChannelId, Arc<[owncord_proto::UserId]>>,
    /// Since when slow mode holds the viewer back.
    pub slow: BTreeMap<ChannelId, std::time::Instant>,
    /// The voice roster.
    pub voice: Vec<owncord_proto::payloads::VoiceStateRow>,
    /// The DM call state.
    pub calls: Arc<crate::rows::CallsView>,
    /// The voice channel sessions.
    pub voice_rooms: Vec<crate::rows::VoiceRoom>,
    /// The open DMs, most recent first.
    pub dms: Vec<Arc<crate::rows::DmRow>>,
    /// The waiting DM message requests, newest first.
    pub dm_requests: Vec<Arc<crate::rows::RequestRow>>,
    /// The users the viewer has blocked, by id.
    pub blocks: Vec<owncord_proto::UserId>,
    /// Where that list stands.
    pub dm_inbox: crate::rows::InboxState,
    /// How often the moderation queues changed.
    pub moderation: crate::rows::ModerationChanges,
    /// The server's policies.
    pub policies: Option<Arc<ServerPolicies>>,
    /// Sidebar pins.
    pub sidebar_pins: Vec<ChannelId>,
    /// The category list.
    pub categories: Vec<Arc<CategoryRow>>,
    /// Custom emoji.
    pub emoji: Vec<Arc<EmojiRow>>,
    /// Custom stickers.
    pub stickers: Vec<Arc<StickerRow>>,
    /// Known threads.
    pub threads: Vec<Arc<crate::rows::ThreadRow>>,
    /// Ended sessions.
    pub ended: Vec<SessionId>,
}

impl DeltaView {
    /// Applies every group in order.
    pub fn apply_all<'a>(&mut self, groups: impl IntoIterator<Item = &'a DeltaGroup>) {
        for g in groups {
            self.apply_group(g);
        }
    }

    /// Applies one group.
    pub fn apply_group(&mut self, group: &DeltaGroup) {
        for d in &group.deltas {
            self.apply(&d.kind, d.session_id);
        }
    }

    /// Applies one delta.
    pub fn apply(&mut self, kind: &DeltaKind, session: SessionId) {
        match kind {
            DeltaKind::MessagesAppended { window, rows } => {
                let list = self.windows.entry(*window).or_default();
                for r in rows {
                    if !list.iter().any(|x| x.key == r.key) {
                        list.push(Arc::clone(r));
                    }
                }
            }
            DeltaKind::MessagesPrepended { window, rows } => {
                let list = self.windows.entry(*window).or_default();
                list.splice(0..0, rows.iter().cloned());
            }
            DeltaKind::MessagesUnloaded { window, keys } => {
                if let Some(l) = self.windows.get_mut(window) {
                    l.retain(|x| !keys.contains(&x.key));
                }
            }
            DeltaKind::HistoryChanged {
                window,
                older,
                newer,
            } => {
                self.history.insert(*window, (*older, *newer));
            }
            DeltaKind::JumpTarget {
                window,
                message,
                landing,
            } => {
                self.jumps.insert(*window, (*message, *landing));
            }
            DeltaKind::MessageReplaced { window, row } => {
                if let Some(slot) = self
                    .windows
                    .get_mut(window)
                    .and_then(|l| l.iter_mut().find(|x| x.key == row.key))
                {
                    *slot = Arc::clone(row);
                }
            }
            DeltaKind::MessageRemoved { window, key } => {
                if let Some(l) = self.windows.get_mut(window) {
                    l.retain(|x| x.key != *key);
                }
            }
            DeltaKind::EchoReconciled { window, local, row } => {
                let list = self.windows.entry(*window).or_default();
                let local_key = MessageKey::Local(*local);
                let already = list.iter().any(|x| x.key == row.key);
                if already {
                    list.retain(|x| x.key != local_key);
                    if let Some(slot) = list.iter_mut().find(|x| x.key == row.key) {
                        *slot = Arc::clone(row);
                    }
                } else if let Some(echo) = list.iter().position(|x| x.key == local_key) {
                    let id = row.server_id();
                    let after = list
                        .iter()
                        .rposition(|x| x.server_id().is_some_and(|x| Some(x) < id))
                        .filter(|at| *at > echo);
                    match after {
                        Some(at) => {
                            list.remove(echo);
                            list.insert(at, Arc::clone(row));
                        }
                        None => {
                            if let Some(slot) = list.get_mut(echo) {
                                *slot = Arc::clone(row);
                            }
                        }
                    }
                } else {
                    list.push(Arc::clone(row));
                }
            }
            DeltaKind::WindowSnapshot {
                window,
                rows,
                stale,
                ..
            } => {
                self.windows.insert(*window, rows.to_vec());
                self.stale.insert(*window, *stale);
            }
            DeltaKind::WindowFreshness { window, stale } => {
                self.stale.insert(*window, *stale);
            }
            DeltaKind::ChannelTreeChanged { channels } => {
                self.channels = channels.to_vec();
            }
            DeltaKind::ChannelRemoved { channel } => {
                self.channels.retain(|c| c.id != *channel);
                self.windows.retain(|w, _| w.0 != *channel);
                self.stale.retain(|w, _| w.0 != *channel);
                self.history.retain(|w, _| w.0 != *channel);
                self.typing.remove(channel);
                self.slow.remove(channel);
                self.unread.remove(channel);
            }
            DeltaKind::MembersSnapshot { members } => {
                self.members = members.iter().map(|(m, _)| (m.id, Arc::clone(m))).collect();
                self.presence = members.iter().map(|(m, p)| (m.id, Arc::clone(p))).collect();
            }
            DeltaKind::MemberChanged { row } => {
                self.members.insert(row.id, Arc::clone(row));
            }
            DeltaKind::MemberRemoved { user } => {
                self.members.remove(user);
                self.presence.remove(user);
            }
            DeltaKind::PresenceChanged { user, presence } => {
                self.presence.insert(*user, Arc::clone(presence));
            }
            DeltaKind::RolesChanged { roles } => {
                self.roles = roles.to_vec();
            }
            DeltaKind::TimeoutsChanged { timeouts } => {
                self.timeouts = timeouts.to_vec();
            }
            DeltaKind::UnreadChanged { channel, unread } => {
                self.unread.insert(*channel, *unread);
            }
            DeltaKind::TypingChanged { channel, users } => {
                self.typing.insert(*channel, Arc::clone(users));
            }
            DeltaKind::SlowModeStarted { channel, at } => {
                self.slow.insert(*channel, *at);
            }
            DeltaKind::VoiceRosterChanged { roster, .. } => {
                self.voice = roster.to_vec();
            }
            DeltaKind::CallsChanged { calls } => {
                self.calls = Arc::clone(calls);
            }
            DeltaKind::VoiceRoomsChanged { rooms } => {
                self.voice_rooms = rooms.to_vec();
            }
            DeltaKind::DmsChanged { dms } => {
                self.dms = dms.to_vec();
            }
            DeltaKind::DmRequestsChanged { requests } => {
                self.dm_requests = requests.to_vec();
            }
            DeltaKind::BlocksChanged { users } => {
                self.blocks = users.to_vec();
            }
            DeltaKind::DmInboxChanged { state } => {
                self.dm_inbox = *state;
            }
            DeltaKind::ModerationChanged { changes } => {
                self.moderation = *changes;
            }
            DeltaKind::PoliciesChanged { policies } => {
                self.policies = Some(Arc::clone(policies));
            }
            // A signal to read a channel's pins again; no state of its own.
            DeltaKind::PinsChanged { .. } => {}
            DeltaKind::SidebarPinsChanged { channels } => {
                self.sidebar_pins = channels.to_vec();
            }
            DeltaKind::CategoriesChanged { categories } => {
                self.categories = categories.to_vec();
            }
            DeltaKind::EmojiChanged { emoji } => {
                self.emoji = emoji.to_vec();
            }
            DeltaKind::StickersChanged { stickers } => {
                self.stickers = stickers.to_vec();
            }
            DeltaKind::ThreadsChanged { threads } => {
                self.threads = threads.to_vec();
            }
            DeltaKind::SessionEnded => {
                // The session is over: nothing pending is left to apply.
                let ended = self.ended.clone();
                *self = Self::default();
                self.ended = ended;
                self.ended.push(session);
            }
        }
    }

    /// The server ids of a window's delivered rows, in display order.
    pub fn server_ids(&self, window: WindowKey) -> Vec<i64> {
        self.windows
            .get(&window)
            .map(|l| {
                l.iter()
                    .filter_map(|r| r.server_id().map(owncord_proto::MessageId::get))
                    .collect()
            })
            .unwrap_or_default()
    }
}
