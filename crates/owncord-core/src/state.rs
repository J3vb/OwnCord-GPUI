//! Authoritative domain state on the tokio side and its reducers for
//! channels and messages (sections 4.1 to 4.3, 5.5).
//!
//! Only the session task owns a [`DomainState`]; every mutation goes
//! through the reducer functions here, which return the deltas the change
//! produced. Nothing here does I/O or awaits.

use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;

use owncord_proto::payloads::{
    Capabilities, ChatDeleted, ChatEdited, ChatMessage, ChatSendOk, MessagePage, ReadyChannel,
    VoiceE2eeAnnounceIn, VoiceStateRow,
};
use owncord_proto::{ChannelId, ClientMessageId, MessageId, RequestId, UserId, WsErrorCode};

use tokio::time::Instant;

use crate::delta::{DeltaKind, Rev, WindowKey};
use crate::members::{Members, ReadyMembers};
use crate::outbox::{Ack, Outbox};
use crate::rows::{ChannelRow, MessageKey, MessageRow, RowState};
use crate::typing::TypingState;

/// Rows kept per open window (section 8: 500 per open conversation).
pub const RESIDENT_ROWS: usize = 500;
/// Rows kept per cached window that is not visible (section 8).
pub const CACHED_ROWS: usize = 100;
/// Non-visible windows kept in the recent cache (section 8).
pub const CACHED_WINDOWS: usize = 8;
/// Deletes remembered while a revalidation fetch is in flight.
const MAX_DELETES_DURING_FETCH: usize = 1_024;

/// One message window.
#[derive(Debug, Default)]
pub struct Window {
    rows: BTreeMap<MessageId, Arc<MessageRow>>,
    stale: bool,
    dm: bool,
    /// Bumped per revalidation; a fetch result for an older generation is
    /// dropped.
    fetch_gen: u64,
    fetching: bool,
    /// No revalidation has completed since the window opened: it is fetched
    /// after the next `auth_ok` even when it is a DM.
    needs_fetch: bool,
    /// Messages deleted while a fetch was in flight: the fetched page may
    /// still list them, and they must not come back.
    deleted_during_fetch: VecDeque<MessageId>,
    /// Visibility order for the recent-window cache.
    last_visible: u64,
}

impl Window {
    /// Delivered rows, oldest first.
    pub fn rows(&self) -> impl Iterator<Item = &Arc<MessageRow>> {
        self.rows.values()
    }

    /// Whether the window is stale.
    pub fn is_stale(&self) -> bool {
        self.stale
    }

    /// The newest known id.
    pub fn newest(&self) -> Option<MessageId> {
        self.rows.keys().next_back().copied()
    }
}

/// The signed-in user as the reducer needs it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Me {
    /// User id.
    pub id: UserId,
    /// Display name for echoes.
    pub name: Arc<str>,
}

/// A started revalidation: fetch this window's history for `generation`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FetchTicket {
    /// The window.
    pub window: WindowKey,
    /// Its generation when the fetch started.
    pub generation: u64,
}

/// The per-session domain state.
#[derive(Debug, Default)]
pub struct DomainState {
    me: Option<Me>,
    channels: BTreeMap<ChannelId, Arc<ChannelRow>>,
    windows: BTreeMap<WindowKey, Window>,
    capabilities: Capabilities,
    voice: BTreeMap<UserId, VoiceStateRow>,
    /// The latest `voice_e2ee_announce` of each peer, with the channel it
    /// was in when it announced (keys are per join).
    voice_keys: BTreeMap<UserId, (ChannelId, Arc<VoiceE2eeAnnounceIn>)>,
    members: Members,
    typing: TypingState,
    outbox: Outbox,
    visible_clock: u64,
    /// Server clock minus device clock, ms.
    clock_offset_ms: i64,
}

fn sorted_tree(channels: &BTreeMap<ChannelId, Arc<ChannelRow>>) -> Arc<[Arc<ChannelRow>]> {
    let mut v: Vec<Arc<ChannelRow>> = channels.values().cloned().collect();
    v.sort_by_key(|c| (c.category_position, c.category_id, c.position, c.id));
    v.into()
}

impl DomainState {
    /// Empty state.
    pub fn new() -> Self {
        Self::default()
    }

    /// The signed-in user.
    pub fn me(&self) -> Option<&Me> {
        self.me.as_ref()
    }

    /// Sets the signed-in user (from `auth_ok`).
    pub fn set_me(&mut self, me: Me) {
        self.me = Some(me);
    }

    /// Capabilities from the latest `ready`.
    pub fn capabilities(&self) -> Capabilities {
        self.capabilities
    }

    /// Members, presence, roles and timeouts.
    pub fn members(&self) -> &Members {
        &self.members
    }

    /// The member reducer, for the session's dispatch.
    pub fn members_mut(&mut self) -> &mut Members {
        &mut self.members
    }

    /// `member_ban`, `user_update` and the like go through
    /// [`DomainState::members_mut`]; a `user_update` of the signed-in user
    /// also renames their echoes.
    pub fn apply_user_update(&mut self, u: &owncord_proto::payloads::UserUpdate) -> Vec<DeltaKind> {
        let out = self.members.apply_user_update(u);
        if let Some(me) = self.me.as_mut()
            && me.id == u.user_id
        {
            // From the frame itself: the member list may not hold the
            // signed-in user (an empty or older `ready`).
            me.name = match &u.display_name {
                Some(Some(n)) if !n.trim().is_empty() => Arc::from(n.as_str()),
                Some(_) => Arc::from(u.username.as_str()),
                None => self
                    .members
                    .get(u.user_id)
                    .map_or_else(|| Arc::clone(&me.name), |r| Arc::clone(&r.name)),
            };
        }
        out
    }

    /// `typing` at `now`; the signed-in user's own frames are ignored.
    pub fn apply_typing(
        &mut self,
        channel: ChannelId,
        user: UserId,
        now: Instant,
    ) -> Vec<DeltaKind> {
        if self.me.as_ref().is_some_and(|me| me.id == user) {
            return Vec::new();
        }
        self.typing.typing(channel, user, now)
    }

    /// Typing entries whose time is up at `now`.
    pub fn expire_typing(&mut self, now: Instant) -> Vec<DeltaKind> {
        self.typing.expire(now)
    }

    /// Clears every typing set (the connection dropped).
    pub fn clear_typing(&mut self) -> Vec<DeltaKind> {
        self.typing.clear()
    }

    /// When the next typing entry ends.
    pub fn next_typing_expiry(&self) -> Option<Instant> {
        self.typing.next_expiry()
    }

    /// `member_ban`: the member leaves and stops typing.
    pub fn apply_ban(&mut self, user: UserId) -> Vec<DeltaKind> {
        let mut out = self.typing.user_gone(user);
        out.extend(self.members.apply_ban(user));
        out
    }

    /// The outbox.
    pub fn outbox(&self) -> &Outbox {
        &self.outbox
    }

    /// The outbox, for the session's send path.
    pub fn outbox_mut(&mut self) -> &mut Outbox {
        &mut self.outbox
    }

    /// Server clock offset in ms.
    pub fn clock_offset_ms(&self) -> i64 {
        self.clock_offset_ms
    }

    /// The window, if open.
    pub fn window(&self, w: WindowKey) -> Option<&Window> {
        self.windows.get(&w)
    }

    /// Every open window key.
    pub fn window_keys(&self) -> Vec<WindowKey> {
        self.windows.keys().copied().collect()
    }

    /// The voice roster: who is in which voice channel.
    pub fn voice_roster(&self) -> Vec<VoiceStateRow> {
        self.voice.values().cloned().collect()
    }

    /// The stored announces of peers still in the channel they announced
    /// in.
    pub fn voice_keys(&self) -> Vec<Arc<VoiceE2eeAnnounceIn>> {
        self.voice_keys
            .values()
            .map(|(_, a)| Arc::clone(a))
            .collect()
    }

    /// The channel tree.
    pub fn channel_tree(&self) -> Arc<[Arc<ChannelRow>]> {
        sorted_tree(&self.channels)
    }

    // ----- channels -------------------------------------------------------

    /// `ready`: replaces channels by diff (unchanged rows keep their `Arc`),
    /// capabilities, the voice roster and the clock. Windows of channels that
    /// are gone are dropped.
    pub fn apply_ready(
        &mut self,
        channels: &[ReadyChannel],
        capabilities: Capabilities,
        voice: &[VoiceStateRow],
        clock_offset_ms: Option<i64>,
    ) -> Vec<DeltaKind> {
        self.apply_ready_with_members(channels, capabilities, voice, clock_offset_ms, None)
    }

    /// [`DomainState::apply_ready`] plus the member side, all in one delta
    /// group: channels first, then members, roles and timeouts.
    pub fn apply_ready_with_members(
        &mut self,
        channels: &[ReadyChannel],
        capabilities: Capabilities,
        voice: &[VoiceStateRow],
        clock_offset_ms: Option<i64>,
        members: Option<ReadyMembers<'_>>,
    ) -> Vec<DeltaKind> {
        let mut out = Vec::new();
        let mut next = BTreeMap::new();
        for c in channels {
            let row = ChannelRow::from_wire(c);
            let kept = match self.channels.get(&c.id) {
                Some(old) if **old == row => Arc::clone(old),
                _ => Arc::new(row),
            };
            next.insert(c.id, kept);
        }
        let removed: Vec<ChannelId> = self
            .channels
            .keys()
            .filter(|id| !next.contains_key(id))
            .copied()
            .collect();
        let changed = !removed.is_empty()
            || next.len() != self.channels.len()
            || next.iter().any(|(id, row)| {
                self.channels
                    .get(id)
                    .is_none_or(|old| !Arc::ptr_eq(old, row))
            });
        for id in removed {
            self.windows.remove(&WindowKey(id));
            self.typing.channel_gone(id);
            out.push(DeltaKind::ChannelRemoved { channel: id });
        }
        self.channels = next;
        if changed {
            out.push(DeltaKind::ChannelTreeChanged {
                channels: self.channel_tree(),
            });
        }
        self.capabilities = capabilities;
        self.voice = voice.iter().map(|v| (v.user_id, v.clone())).collect();
        self.retain_voice_keys();
        if let Some(offset) = clock_offset_ms {
            self.clock_offset_ms = offset;
        }
        // Typing is not replayed: whatever was shown before is stale.
        out.extend(self.typing.clear());
        if let Some(m) = members {
            out.extend(self.members.apply_ready(m));
        }
        out
    }

    /// `channel_create` or `channel_update`.
    pub fn apply_channel_upsert(&mut self, c: &ReadyChannel) -> Vec<DeltaKind> {
        let row = match self.channels.get(&c.id) {
            Some(old) => old.updated_by(c),
            None => ChannelRow::from_wire(c),
        };
        if self.channels.get(&c.id).is_some_and(|old| **old == row) {
            return Vec::new();
        }
        self.channels.insert(c.id, Arc::new(row));
        vec![DeltaKind::ChannelTreeChanged {
            channels: self.channel_tree(),
        }]
    }

    /// `channel_delete`.
    pub fn apply_channel_delete(&mut self, id: ChannelId) -> Vec<DeltaKind> {
        let had_typing = self.typing.channel_gone(id);
        let had = self.channels.remove(&id).is_some();
        let had_window = self.windows.remove(&WindowKey(id)).is_some();
        if had || had_window {
            vec![DeltaKind::ChannelRemoved { channel: id }]
        } else if had_typing {
            vec![DeltaKind::TypingChanged {
                channel: id,
                users: Arc::from([]),
            }]
        } else {
            Vec::new()
        }
    }

    // ----- voice roster ---------------------------------------------------

    /// `voice_state`.
    pub fn apply_voice_state(&mut self, row: &VoiceStateRow) {
        self.voice.insert(row.user_id, row.clone());
        self.retain_voice_keys();
    }

    /// `voice_e2ee_announce`, live or from `voice_roster`. Kept only for
    /// another user the roster shows in this user's voice channel; returns
    /// whether it was kept.
    pub fn apply_voice_announce(&mut self, announce: Arc<VoiceE2eeAnnounceIn>) -> bool {
        let Some(me) = self.me.as_ref().map(|m| m.id) else {
            return false;
        };
        let channel_of = |u: &UserId| self.voice.get(u).map(|v| v.channel_id);
        let Some(channel) = channel_of(&announce.user_id)
            .filter(|c| announce.user_id != me && channel_of(&me) == Some(*c))
        else {
            return false;
        };
        self.voice_keys
            .insert(announce.user_id, (channel, announce));
        true
    }

    /// Drops the keys of peers that left voice or changed channel, and
    /// every key once this user is out of the channel they were stored
    /// for.
    fn retain_voice_keys(&mut self) {
        let mine = self
            .me
            .as_ref()
            .and_then(|m| self.voice.get(&m.id))
            .map(|v| v.channel_id);
        let voice = &self.voice;
        self.voice_keys.retain(|user, (channel, _)| {
            Some(*channel) == mine && voice.get(user).is_some_and(|v| v.channel_id == *channel)
        });
    }

    /// `voice_leave` broadcast. Returns whether the roster changed.
    pub fn apply_voice_left(&mut self, channel: ChannelId, user: UserId) -> bool {
        if self
            .voice
            .get(&user)
            .is_some_and(|v| v.channel_id == channel)
        {
            self.voice.remove(&user);
            self.retain_voice_keys();
            true
        } else {
            false
        }
    }

    // ----- windows --------------------------------------------------------

    /// Opens `w` if needed and marks it visible now.
    pub fn open_window(&mut self, w: WindowKey, dm: bool) {
        self.visible_clock = self.visible_clock.saturating_add(1);
        let clock = self.visible_clock;
        let win = self.windows.entry(w).or_insert_with(|| Window {
            stale: true,
            needs_fetch: true,
            ..Window::default()
        });
        win.dm = dm;
        win.last_visible = clock;
    }

    /// Marks a window stale (it lost its subscription) and trims the recent
    /// cache. Returns the deltas.
    pub fn mark_stale(&mut self, w: WindowKey, visible: &[WindowKey]) -> Vec<DeltaKind> {
        let mut out = Vec::new();
        if let Some(win) = self.windows.get_mut(&w)
            && !win.stale
        {
            win.stale = true;
            out.push(DeltaKind::WindowFreshness {
                window: w,
                stale: true,
            });
        }
        // Keep at most CACHED_WINDOWS non-visible windows, trimmed.
        let mut hidden: Vec<(u64, WindowKey)> = self
            .windows
            .iter()
            .filter(|(k, _)| !visible.contains(k))
            .map(|(k, v)| (v.last_visible, *k))
            .collect();
        hidden.sort();
        while hidden.len() > CACHED_WINDOWS {
            let (_, k) = hidden.remove(0);
            self.windows.remove(&k);
        }
        for (_, k) in hidden {
            if let Some(win) = self.windows.get_mut(&k) {
                while win.rows.len() > CACHED_ROWS {
                    win.rows.pop_first();
                }
            }
        }
        out
    }

    /// Starts a revalidation of `w`: bumps its generation. `None` when the
    /// window is not open.
    pub fn begin_fetch(&mut self, w: WindowKey) -> Option<FetchTicket> {
        let win = self.windows.get_mut(&w)?;
        win.fetch_gen = win.fetch_gen.wrapping_add(1);
        win.fetching = true;
        win.deleted_during_fetch.clear();
        Some(FetchTicket {
            window: w,
            generation: win.fetch_gen,
        })
    }

    /// Whether `w` is a DM window.
    pub fn is_dm(&self, w: WindowKey) -> bool {
        self.windows.get(&w).is_some_and(|win| win.dm)
    }

    /// Whether no revalidation of `w` has completed since it opened.
    pub fn needs_fetch(&self, w: WindowKey) -> bool {
        self.windows.get(&w).is_some_and(|win| win.needs_fetch)
    }

    /// The newest known id of `w`.
    pub fn newest(&self, w: WindowKey) -> Option<MessageId> {
        self.windows.get(&w).and_then(Window::newest)
    }

    /// Merges a revalidation result: fetched rows are added or replace
    /// resident ones; resident rows inside the fetched id range that the
    /// server no longer lists are removed (deletes missed while stale);
    /// deletes seen during the fetch stay deleted. When `contiguous` is
    /// false the pages do not reach the resident rows (more was missed than
    /// one revalidation reads), so the rows up to the newest fetched id are
    /// replaced by the pages; rows newer than the pages (delivered live
    /// while the fetch ran) stay. History rows carry no
    /// `client_message_id` (REST omits it), so outbox echoes are reconciled
    /// by `chat_send_ok` and the `chat_message` broadcast alone. Emits one
    /// `WindowSnapshot` (outbox echoes included) with the new freshness.
    pub fn finish_fetch(
        &mut self,
        ticket: FetchTicket,
        pages: &[MessagePage],
        contiguous: bool,
        live: bool,
        rev: Rev,
    ) -> Vec<DeltaKind> {
        let Some(win) = self.windows.get_mut(&ticket.window) else {
            return Vec::new();
        };
        if win.fetch_gen != ticket.generation || !win.fetching {
            return Vec::new();
        }
        win.fetching = false;
        win.needs_fetch = false;
        let fetched: Vec<&ChatMessage> = pages
            .iter()
            .flat_map(|p| p.messages.iter())
            .filter(|m| m.channel_id == ticket.window.0)
            .collect();
        if let (Some(lo), Some(hi)) = (
            fetched.iter().map(|m| m.id).min(),
            fetched.iter().map(|m| m.id).max(),
        ) {
            let listed: std::collections::BTreeSet<MessageId> =
                fetched.iter().map(|m| m.id).collect();
            // A gap: everything up to the newest fetched row is replaced.
            win.rows
                .retain(|id, _| (contiguous && *id < lo) || *id > hi || listed.contains(id));
        } else if !contiguous {
            win.rows.clear();
        }
        for m in fetched {
            if win.deleted_during_fetch.contains(&m.id) {
                continue;
            }
            let mut row = MessageRow::from_wire(m);
            // REST rows carry no `client_message_id`: a row the live path
            // already reconciled keeps its own.
            if row.client_message_id.is_none()
                && let Some(old) = win.rows.get(&m.id)
            {
                row.client_message_id = old.client_message_id;
            }
            match win.rows.get(&m.id) {
                Some(old) if **old == row => {}
                _ => {
                    win.rows.insert(m.id, Arc::new(row));
                }
            }
        }
        while win.rows.len() > RESIDENT_ROWS {
            win.rows.pop_first();
        }
        win.deleted_during_fetch.clear();
        win.stale = !live;
        vec![self.snapshot(ticket.window, rev)]
    }

    /// The fetch failed: the window stays as it is (stale when not live).
    pub fn fail_fetch(&mut self, ticket: FetchTicket) {
        if let Some(win) = self.windows.get_mut(&ticket.window)
            && win.fetch_gen == ticket.generation
        {
            win.fetching = false;
        }
    }

    /// The whole window as a snapshot delta, outbox echoes last.
    pub fn snapshot(&self, w: WindowKey, rev: Rev) -> DeltaKind {
        let mut rows: Vec<Arc<MessageRow>> = Vec::new();
        let mut stale = true;
        if let Some(win) = self.windows.get(&w) {
            rows.extend(win.rows.values().cloned());
            stale = win.stale;
        }
        if let Some(me) = &self.me {
            rows.extend(
                self.outbox
                    .echoes_for(w.0, me.id, &me.name)
                    .into_iter()
                    .map(Arc::new),
            );
        }
        DeltaKind::WindowSnapshot {
            window: w,
            rev,
            rows: rows.into(),
            stale,
        }
    }

    // ----- messages -------------------------------------------------------

    /// Inserts a delivered row, keeping the resident cap. Returns the evicted
    /// keys and whether the row went to the end (append order holds).
    fn insert_row(
        win: &mut Window,
        row: Arc<MessageRow>,
        id: MessageId,
    ) -> (Vec<MessageKey>, bool) {
        let at_end = win.rows.keys().next_back().is_none_or(|last| *last < id);
        win.rows.insert(id, row);
        let mut evicted = Vec::new();
        while win.rows.len() > RESIDENT_ROWS {
            if let Some((old, _)) = win.rows.pop_first() {
                evicted.push(MessageKey::Server(old));
            }
        }
        (evicted, at_end)
    }

    /// `chat_message`: the author stops typing there, and the row goes to
    /// its window. A message the window already holds (a replay) is older
    /// than any typing shown now, so it leaves typing alone.
    pub fn apply_chat_message(&mut self, m: &ChatMessage, rev: Rev) -> Vec<DeltaKind> {
        let replay = self
            .windows
            .get(&WindowKey(m.channel_id))
            .is_some_and(|w| w.rows.contains_key(&m.id));
        let mut out = if replay {
            Vec::new()
        } else {
            self.typing.stopped(m.channel_id, m.user.id)
        };
        out.extend(self.chat_message_rows(m, rev));
        out
    }

    fn chat_message_rows(&mut self, m: &ChatMessage, rev: Rev) -> Vec<DeltaKind> {
        let w = WindowKey(m.channel_id);
        let mine = self.me.as_ref().is_some_and(|me| me.id == m.user.id);
        let Some(win) = self.windows.get_mut(&w) else {
            if mine {
                let _ = self.outbox.acknowledge(m.client_message_id, None, m.id);
            }
            return Vec::new();
        };
        let row = Arc::new(MessageRow::from_wire(m));
        let known = win.rows.get(&m.id).cloned();
        // The echo is reconciled whether or not history already brought the
        // row in.
        let ack = if mine {
            self.outbox.acknowledge(m.client_message_id, None, m.id)
        } else {
            Ack::Unknown
        };
        let Some(win) = self.windows.get_mut(&w) else {
            return Vec::new();
        };
        if let Some(existing) = known {
            let unchanged = *existing == *row;
            let row = if unchanged {
                existing
            } else {
                win.rows.insert(m.id, Arc::clone(&row));
                row
            };
            return match ack {
                Ack::Reconciled { local, .. } => vec![DeltaKind::EchoReconciled {
                    window: w,
                    local,
                    row,
                }],
                Ack::AlreadyAcked | Ack::Unknown if unchanged => Vec::new(),
                Ack::AlreadyAcked | Ack::Unknown => {
                    vec![DeltaKind::MessageReplaced { window: w, row }]
                }
            };
        }
        let (evicted, at_end) = Self::insert_row(win, Arc::clone(&row), m.id);
        if !at_end {
            return vec![self.snapshot(w, rev)];
        }
        let mut out: Vec<DeltaKind> = match ack {
            Ack::Reconciled { local, .. } => vec![DeltaKind::EchoReconciled {
                window: w,
                local,
                row,
            }],
            Ack::AlreadyAcked | Ack::Unknown => vec![DeltaKind::MessagesAppended {
                window: w,
                rows: vec![row],
            }],
        };
        out.extend(
            evicted
                .into_iter()
                .map(|key| DeltaKind::MessageRemoved { window: w, key }),
        );
        out
    }

    /// `chat_send_ok`, matched by `client_message_id` or envelope id.
    pub fn apply_chat_send_ok(
        &mut self,
        ok: &ChatSendOk,
        request: Option<RequestId>,
        rev: Rev,
    ) -> Vec<DeltaKind> {
        let Ack::Reconciled {
            local,
            channel,
            content,
            rich,
        } = self
            .outbox
            .acknowledge(ok.client_message_id, request, ok.message_id)
        else {
            return Vec::new();
        };
        let w = WindowKey(channel);
        let Some(me) = self.me.clone() else {
            return Vec::new();
        };
        let Some(win) = self.windows.get_mut(&w) else {
            return Vec::new();
        };
        // History may already hold the row: merge by message id.
        if let Some(existing) = win.rows.get(&ok.message_id) {
            return vec![DeltaKind::EchoReconciled {
                window: w,
                local,
                row: Arc::clone(existing),
            }];
        }
        let row = Arc::new(MessageRow {
            key: MessageKey::Server(ok.message_id),
            channel,
            author: me.id,
            author_name: me.name,
            content,
            rich,
            timestamp: Arc::from(ok.timestamp.0.as_str()),
            edited_at: None,
            attachments: 0,
            client_message_id: Some(local),
            state: RowState::Delivered,
        });
        let (evicted, at_end) = Self::insert_row(win, Arc::clone(&row), ok.message_id);
        if !at_end {
            return vec![self.snapshot(w, rev)];
        }
        let mut out = vec![DeltaKind::EchoReconciled {
            window: w,
            local,
            row,
        }];
        out.extend(
            evicted
                .into_iter()
                .map(|key| DeltaKind::MessageRemoved { window: w, key }),
        );
        out
    }

    /// `chat_edited`.
    pub fn apply_chat_edited(&mut self, e: &ChatEdited) -> Vec<DeltaKind> {
        let w = WindowKey(e.channel_id);
        let Some(win) = self.windows.get_mut(&w) else {
            return Vec::new();
        };
        let Some(old) = win.rows.get(&e.message_id) else {
            return Vec::new();
        };
        let mut row = (**old).clone();
        row.set_content(&e.content);
        row.edited_at = e.edited_at.as_ref().map(|t| Arc::from(t.0.as_str()));
        if let Some(list) = &e.attachments {
            row.attachments = u32::try_from(list.len()).unwrap_or(u32::MAX);
        }
        if row == **old {
            return Vec::new();
        }
        let row = Arc::new(row);
        win.rows.insert(e.message_id, Arc::clone(&row));
        vec![DeltaKind::MessageReplaced { window: w, row }]
    }

    /// `chat_deleted`.
    pub fn apply_chat_deleted(&mut self, d: &ChatDeleted) -> Vec<DeltaKind> {
        let w = WindowKey(d.channel_id);
        let Some(win) = self.windows.get_mut(&w) else {
            return Vec::new();
        };
        if win.fetching && win.deleted_during_fetch.len() < MAX_DELETES_DURING_FETCH {
            win.deleted_during_fetch.push_back(d.message_id);
        }
        if win.rows.remove(&d.message_id).is_some() {
            vec![DeltaKind::MessageRemoved {
                window: w,
                key: MessageKey::Server(d.message_id),
            }]
        } else {
            Vec::new()
        }
    }

    /// A user send: the echo row is appended to its window, if open.
    pub fn echo_appended(&self, id: ClientMessageId, channel: ChannelId) -> Vec<DeltaKind> {
        self.echo_delta(id, channel, true)
    }

    /// An echo's state changed (failed, retried).
    pub fn echo_changed(&self, id: ClientMessageId, channel: ChannelId) -> Vec<DeltaKind> {
        self.echo_delta(id, channel, false)
    }

    fn echo_delta(
        &self,
        id: ClientMessageId,
        channel: ChannelId,
        appended: bool,
    ) -> Vec<DeltaKind> {
        let w = WindowKey(channel);
        let (Some(me), true) = (&self.me, self.windows.contains_key(&w)) else {
            return Vec::new();
        };
        let Some(row) = self.outbox.echo_row(id, me.id, &me.name) else {
            return Vec::new();
        };
        let row = Arc::new(row);
        if appended {
            vec![DeltaKind::MessagesAppended {
                window: w,
                rows: vec![row],
            }]
        } else {
            vec![DeltaKind::MessageReplaced { window: w, row }]
        }
    }

    /// An `error` answered an outbox send: the echo fails.
    pub fn refuse_send(
        &mut self,
        request: RequestId,
        code: Option<WsErrorCode>,
    ) -> Option<(ClientMessageId, ChannelId)> {
        let id = self.outbox.refuse(request, code)?;
        let channel = self.outbox_channel(id)?;
        Some((id, channel))
    }

    /// The channel of an outbox entry.
    pub fn outbox_channel(&self, id: ClientMessageId) -> Option<ChannelId> {
        let me = self.me.as_ref()?;
        self.outbox.echo_row(id, me.id, &me.name).map(|r| r.channel)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use owncord_proto::payloads::Timestamp;

    fn msg(id: i64, ch: i64, user: i64, text: &str, cmid: Option<ClientMessageId>) -> ChatMessage {
        let mut v: ChatMessage = serde_json::from_value(serde_json::json!({
            "id": id, "channel_id": ch,
            "user": {"id": user, "username": format!("u{user}")},
            "content": text, "timestamp": "2026-12-16T00:00:00Z"
        }))
        .unwrap();
        v.client_message_id = cmid;
        v
    }

    fn state() -> DomainState {
        let mut s = DomainState::new();
        s.set_me(Me {
            id: UserId::new(1).unwrap(),
            name: Arc::from("me"),
        });
        s.open_window(WindowKey(ChannelId::new(5).unwrap()), false);
        s
    }

    #[test]
    fn duplicate_chat_message_is_ignored_and_edits_replace() {
        let mut s = state();
        let m = msg(10, 5, 2, "a", None);
        assert_eq!(s.apply_chat_message(&m, Rev(1)).len(), 1);
        assert!(s.apply_chat_message(&m, Rev(2)).is_empty());
        let e: ChatEdited = serde_json::from_value(serde_json::json!({
            "message_id": 10, "channel_id": 5, "content": "b", "edited_at": "t"
        }))
        .unwrap();
        assert!(matches!(
            s.apply_chat_edited(&e).as_slice(),
            [DeltaKind::MessageReplaced { .. }]
        ));
    }

    #[test]
    fn send_ok_then_broadcast_reconciles_once() {
        let mut s = state();
        let ch = ChannelId::new(5).unwrap();
        let id = s
            .outbox_mut()
            .enqueue(ch, "hello", 1_800_000_000_000, [7; 16])
            .unwrap();
        let req = RequestId::from_random_bytes([1; 16]);
        s.outbox_mut()
            .frame_for(id, req, tokio::time::Instant::now());
        let ok = ChatSendOk {
            message_id: MessageId::new(20).unwrap(),
            timestamp: Timestamp("t".into()),
            client_message_id: Some(id),
            deduplicated: false,
            skipped_attachment_ids: Vec::new(),
        };
        assert!(matches!(
            s.apply_chat_send_ok(&ok, Some(req), Rev(1)).as_slice(),
            [DeltaKind::EchoReconciled { .. }]
        ));
        // The broadcast of the same message changes nothing visible but the
        // timestamp text; the deduplicated retry ack is a no-op.
        let m = msg(20, 5, 1, "hello", Some(id));
        let d = s.apply_chat_message(&m, Rev(2));
        assert!(
            d.iter()
                .all(|k| matches!(k, DeltaKind::MessageReplaced { .. }))
        );
        assert!(s.apply_chat_send_ok(&ok, Some(req), Rev(3)).is_empty());
        assert_eq!(s.window(WindowKey(ch)).unwrap().rows().count(), 1);
    }

    #[test]
    fn fetch_removes_rows_deleted_while_stale_and_keeps_deletes_seen_during_fetch() {
        let mut s = state();
        let w = WindowKey(ChannelId::new(5).unwrap());
        for id in [1, 2, 3] {
            s.apply_chat_message(&msg(id, 5, 2, "x", None), Rev(1));
        }
        let ticket = s.begin_fetch(w).unwrap();
        // Deleted live while the fetch was in flight.
        s.apply_chat_deleted(&ChatDeleted {
            message_id: MessageId::new(3).unwrap(),
            channel_id: w.0,
        });
        // The page (fetched before the delete) lists 1 and 3 and a new 4;
        // 2 was deleted while the window was stale.
        let page = MessagePage {
            messages: vec![
                msg(1, 5, 2, "x", None),
                msg(3, 5, 2, "x", None),
                msg(4, 5, 2, "x", None),
            ],
            has_more: false,
        };
        let d = s.finish_fetch(ticket, &[page], true, true, Rev(5));
        let DeltaKind::WindowSnapshot { rows, stale, .. } = &d[0] else {
            panic!("expected a snapshot");
        };
        let ids: Vec<i64> = rows
            .iter()
            .filter_map(|r| r.server_id())
            .map(MessageId::get)
            .collect();
        assert_eq!(ids, vec![1, 4]);
        assert!(!stale);
        // A result for an old generation is dropped.
        assert!(s.finish_fetch(ticket, &[], true, true, Rev(6)).is_empty());
    }

    fn echo_rows(s: &DomainState, w: WindowKey) -> Vec<MessageKey> {
        let DeltaKind::WindowSnapshot { rows, .. } = s.snapshot(w, Rev(99)) else {
            panic!("expected a snapshot");
        };
        rows.iter().map(|r| r.key).collect()
    }

    /// History brings the user's row in before its broadcast: the broadcast
    /// still reconciles the echo, so the window shows one delivered row.
    #[test]
    fn a_broadcast_for_a_fetched_row_still_reconciles_the_echo() {
        let mut s = state();
        let w = WindowKey(ChannelId::new(5).unwrap());
        let id = s
            .outbox_mut()
            .enqueue(w.0, "hello", 1_800_000_000_000, [7; 16])
            .unwrap();
        let req = RequestId::from_random_bytes([1; 16]);
        s.outbox_mut()
            .frame_for(id, req, tokio::time::Instant::now());
        // History does not carry client_message_id.
        let ticket = s.begin_fetch(w).unwrap();
        let page = MessagePage {
            messages: vec![msg(20, 5, 1, "hello", None)],
            has_more: false,
        };
        s.finish_fetch(ticket, &[page], true, true, Rev(2));
        let d = s.apply_chat_message(&msg(20, 5, 1, "hello", Some(id)), Rev(3));
        assert!(
            matches!(d.as_slice(), [DeltaKind::EchoReconciled { local, .. }] if *local == id),
            "{d:?}"
        );
        assert!(s.outbox().is_empty());
        let mid = MessageId::new(20).unwrap();
        assert_eq!(echo_rows(&s, w), vec![MessageKey::Server(mid)]);
    }

    /// A revalidation that lands after the live row keeps the row's
    /// `client_message_id`, which REST rows do not carry.
    #[test]
    fn a_fetch_after_the_live_row_keeps_its_client_message_id() {
        let mut s = state();
        let w = WindowKey(ChannelId::new(5).unwrap());
        let id = s
            .outbox_mut()
            .enqueue(w.0, "hello", 1_800_000_000_000, [7; 16])
            .unwrap();
        let ticket = s.begin_fetch(w).unwrap();
        s.apply_chat_message(&msg(20, 5, 1, "hello", Some(id)), Rev(2));
        let page = MessagePage {
            messages: vec![msg(20, 5, 1, "hello", None)],
            has_more: false,
        };
        s.finish_fetch(ticket, &[page], true, true, Rev(3));
        let row = s.window(w).unwrap().rows().next().unwrap().clone();
        assert_eq!(row.client_message_id, Some(id));
    }

    /// Pages that do not reach the resident rows replace the window up to
    /// the newest fetched row; a row delivered live during the fetch stays.
    #[test]
    fn a_fetch_that_leaves_a_gap_replaces_the_window() {
        let mut s = state();
        let w = WindowKey(ChannelId::new(5).unwrap());
        for id in [1, 2, 3] {
            s.apply_chat_message(&msg(id, 5, 2, "x", None), Rev(1));
        }
        let ticket = s.begin_fetch(w).unwrap();
        s.apply_chat_message(&msg(950, 5, 2, "live", None), Rev(1));
        let page = MessagePage {
            messages: vec![msg(900, 5, 2, "x", None), msg(901, 5, 2, "x", None)],
            has_more: true,
        };
        s.finish_fetch(ticket, &[page], false, true, Rev(2));
        let ids: Vec<i64> = s
            .window(w)
            .unwrap()
            .rows()
            .filter_map(|r| r.server_id())
            .map(MessageId::get)
            .collect();
        assert_eq!(ids, vec![900, 901, 950]);
    }

    #[test]
    fn resident_cap_evicts_oldest() {
        let mut s = state();
        for id in 1..=i64::try_from(RESIDENT_ROWS).unwrap() + 3 {
            s.apply_chat_message(&msg(id, 5, 2, "x", None), Rev(1));
        }
        let w = WindowKey(ChannelId::new(5).unwrap());
        assert_eq!(s.window(w).unwrap().rows().count(), RESIDENT_ROWS);
    }

    #[test]
    fn ready_orders_channels_members_roles_timeouts_and_clears_typing() {
        use owncord_proto::payloads::{WireMember, WireRole, WireTimeout};
        let mut s = state();
        let t0 = Instant::now();
        s.apply_typing(ChannelId::new(5).unwrap(), UserId::new(2).unwrap(), t0);
        let channels: Vec<ReadyChannel> = serde_json::from_value(serde_json::json!([
            {"id": 5, "name": "general", "type": "text", "position": 0}
        ]))
        .unwrap();
        let members: Vec<WireMember> = serde_json::from_value(serde_json::json!([
            {"id": 2, "username": "b", "status": "online"}
        ]))
        .unwrap();
        let roles: Vec<WireRole> =
            serde_json::from_value(serde_json::json!([{"id": 4, "name": "Member"}])).unwrap();
        let timeouts: Vec<WireTimeout> = serde_json::from_value(serde_json::json!([
            {"user_id": 2, "expires_at": "2026-12-17T00:00:00Z"}
        ]))
        .unwrap();
        let d = s.apply_ready_with_members(
            &channels,
            Capabilities::default(),
            &[],
            None,
            Some(ReadyMembers {
                members: &members,
                roles: &roles,
                timeouts: Some(&timeouts),
                activities: None,
                listening: None,
            }),
        );
        let kinds: Vec<&str> = d
            .iter()
            .map(|k| match k {
                DeltaKind::ChannelTreeChanged { .. } => "tree",
                DeltaKind::TypingChanged { .. } => "typing",
                DeltaKind::MembersSnapshot { .. } => "members",
                DeltaKind::RolesChanged { .. } => "roles",
                DeltaKind::TimeoutsChanged { .. } => "timeouts",
                _ => "other",
            })
            .collect();
        assert_eq!(kinds, ["tree", "typing", "members", "roles", "timeouts"]);
        assert_eq!(s.next_typing_expiry(), None);
    }

    #[test]
    fn a_message_ends_its_author_typing_and_own_typing_is_ignored() {
        let mut s = state();
        let t0 = Instant::now();
        let c = ChannelId::new(5).unwrap();
        assert!(
            s.apply_typing(c, UserId::new(1).unwrap(), t0).is_empty(),
            "me"
        );
        assert_eq!(s.apply_typing(c, UserId::new(2).unwrap(), t0).len(), 1);
        let d = s.apply_chat_message(&msg(10, 5, 2, "hi", None), Rev(1));
        assert!(matches!(
            d.as_slice(),
            [DeltaKind::TypingChanged { users, .. }, DeltaKind::MessagesAppended { .. }]
                if users.is_empty()
        ));
    }

    #[test]
    fn a_replayed_message_leaves_typing_and_a_channel_delete_clears_it() {
        let mut s = state();
        let t0 = Instant::now();
        let c = ChannelId::new(5).unwrap();
        s.apply_chat_message(&msg(10, 5, 2, "hi", None), Rev(1));
        s.apply_typing(c, UserId::new(2).unwrap(), t0);
        let d = s.apply_chat_message(&msg(10, 5, 2, "hi", None), Rev(2));
        assert!(
            !d.iter()
                .any(|k| matches!(k, DeltaKind::TypingChanged { .. })),
            "{d:?}"
        );
        // A channel this state never listed still tells the view its
        // typing set is gone.
        let other = ChannelId::new(77).unwrap();
        s.apply_typing(other, UserId::new(3).unwrap(), t0);
        assert!(matches!(
            s.apply_channel_delete(other).as_slice(),
            [DeltaKind::TypingChanged { users, .. }] if users.is_empty()
        ));
        assert!(s.apply_channel_delete(other).is_empty());
    }

    #[test]
    fn a_self_rename_reaches_echoes_without_a_member_row() {
        let mut s = state();
        let u: owncord_proto::payloads::UserUpdate = serde_json::from_value(serde_json::json!({
            "user_id": 1, "username": "me2", "display_name": "Nick"
        }))
        .unwrap();
        assert!(s.apply_user_update(&u).is_empty(), "no member row");
        assert_eq!(&*s.me().unwrap().name, "Nick");
        let u: owncord_proto::payloads::UserUpdate = serde_json::from_value(serde_json::json!({
            "user_id": 1, "username": "me2", "display_name": null
        }))
        .unwrap();
        s.apply_user_update(&u);
        assert_eq!(&*s.me().unwrap().name, "me2");
    }
}
