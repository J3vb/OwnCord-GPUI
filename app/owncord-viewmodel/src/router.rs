//! `ViewModels`: routes delta groups from the event pump to the entities
//! and notifies only the entities that changed (section 4.7: chatty data
//! never wakes the message list).

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{App, AppContext as _, Entity, Subscription, Task, WeakEntity};
use jiff::tz::TimeZone;
use owncord_bridge::{EventPump, PumpBudget, Wake};
use owncord_client::notify::Level;
use owncord_client::notify_choices::{AdminLevels, Mute};
use owncord_client::types::{
    CallStatus, ChannelId, ChannelKind, ChannelRow, DeltaGroup, DeltaKind, ServerPolicies,
    SessionId, SharedAccumulator, UserId, VoiceRoom, WindowKey,
};

use crate::activity::{Activity, Quiet, UnreadCounts};
use crate::calls::{DmCallView, DmCalls};
use crate::channel_tree::ChannelTree;
use crate::composer_draft::ComposerDrafts;
use crate::direct::DirectMessages;
use crate::emoji_catalog::RecentEmoji;
use crate::layout::Layout;
use crate::member_list::MemberList;
use crate::message_window::MessageWindow;
use crate::navigator::{GonePlace, Navigator};
use crate::notify_levels::NotifyLevels;
use crate::pins::PinChanges;
use crate::requests::DmRequests;
use crate::room_info::{RoomInfo, room_info};
use crate::server_list::ServerList;
use crate::source::AccumulatorSource;
use crate::threads::ThreadList;
use crate::voice::{Moderation, VoiceCall, VoiceControl, VoiceRoster};
use crate::voice_channel::{VoiceModeration, voice_moderation};

/// Most ended sessions remembered (their late groups are dropped). Session
/// ids only grow, so older ones are covered by [`ViewModels::floor`].
const ENDED_KEPT: usize = 64;

/// What one group did (tests and counters).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Applied {
    /// The group belonged to an ended session and was dropped.
    pub dropped: bool,
    /// The channel tree changed.
    pub tree: bool,
    /// The member list changed.
    pub members: bool,
    /// Unread counters or typing changed.
    pub activity: bool,
    /// The DM list changed.
    pub dms: bool,
    /// The waiting message requests changed.
    pub requests: bool,
    /// Message windows that changed.
    pub windows: usize,
    /// The group ended its session.
    pub ended: bool,
}

/// Called once per applied `SessionEnded` barrier (the app passes
/// `ClientHandle::ack_session_ended`).
pub type OnSessionEnded = Rc<dyn Fn(SessionId)>;

/// The app's view-model entities and the delta routing between them.
pub struct ViewModels {
    /// The server list (top bar).
    pub servers: Entity<ServerList>,
    /// The channel tree of the live session.
    pub tree: Entity<ChannelTree>,
    /// The member list of the live session.
    pub members: Entity<MemberList>,
    /// Unread counters and typing, by session.
    pub activity: Entity<Activity>,
    /// The open DMs, by session.
    pub direct: Entity<DirectMessages>,
    /// The waiting DM message requests, by session (D-136).
    pub requests: Entity<DmRequests>,
    /// Navigation.
    pub navigator: Entity<Navigator>,
    /// Unsent composer text per conversation (no observers).
    pub drafts: Entity<ComposerDrafts>,
    /// The call and the user's own mute and deafen (voice panel, user bar).
    pub voice: Entity<VoiceCall>,
    /// DM calls: what rings, the user's own ring, by session.
    pub calls: Entity<DmCalls>,
    /// Pin changes per channel (the pins list).
    pub pins: Entity<PinChanges>,
    /// The threads each session knows (chips, the thread panel).
    pub threads: Entity<ThreadList>,
    /// The user's notification levels and mutes, by server.
    pub notify_levels: Entity<NotifyLevels>,
    /// How the user left the window, by server.
    pub layout: Entity<Layout>,
    /// The emoji the viewer picked last (picker, quick reactions).
    pub recent_emoji: Entity<RecentEmoji>,
    /// Who is in which voice channel, per session.
    rosters: HashMap<SessionId, VoiceRoster>,
    /// Each session's channels: the tree holds only the one on screen.
    channels: HashMap<SessionId, Arc<[Arc<ChannelRow>]>>,
    /// The running session of each voice channel in use, per session.
    rooms: HashMap<SessionId, Arc<[VoiceRoom]>>,
    /// Each session's server policies (link cards, upload limits).
    policies: HashMap<SessionId, Arc<ServerPolicies>>,
    windows: HashMap<WindowKey, Entity<MessageWindow>>,
    tz: TimeZone,
    ended: Vec<SessionId>,
    floor: u64,
    on_ended: OnSessionEnded,
}

impl std::fmt::Debug for ViewModels {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ViewModels")
            .field("windows", &self.windows.len())
            .field("ended", &self.ended)
            .finish_non_exhaustive()
    }
}

impl ViewModels {
    /// Creates the entities. Times are shown in `tz` (read once at start,
    /// off the frame path).
    pub fn new(cx: &mut App, tz: TimeZone, on_ended: OnSessionEnded) -> Self {
        Self {
            servers: cx.new(|_| ServerList::new()),
            tree: cx.new(|_| ChannelTree::new()),
            members: cx.new(|_| MemberList::new()),
            activity: cx.new(|_| Activity::new()),
            direct: cx.new(|_| DirectMessages::new()),
            requests: cx.new(|_| DmRequests::new()),
            navigator: cx.new(|_| Navigator::new()),
            drafts: cx.new(|_| ComposerDrafts::new()),
            voice: cx.new(|_| VoiceCall::new()),
            calls: cx.new(|_| DmCalls::new()),
            pins: cx.new(|_| PinChanges::new()),
            threads: cx.new(|_| ThreadList::new()),
            notify_levels: cx.new(|_| NotifyLevels::default()),
            layout: cx.new(|_| Layout::default()),
            recent_emoji: cx.new(|_| RecentEmoji::new()),
            rosters: HashMap::new(),
            channels: HashMap::new(),
            rooms: HashMap::new(),
            policies: HashMap::new(),
            windows: HashMap::new(),
            tz,
            ended: Vec::new(),
            floor: 0,
            on_ended,
        }
    }

    /// `session`'s server policies; the defaults until its `auth_ok`.
    pub fn policies(&self, session: SessionId) -> Arc<ServerPolicies> {
        self.policies.get(&session).cloned().unwrap_or_default()
    }

    /// Channel `channel` of `session`, on screen or not.
    pub fn channel(&self, session: SessionId, channel: ChannelId) -> Option<&Arc<ChannelRow>> {
        let list = self.channels.get(&session)?;
        list.iter().find(|c| c.id == channel)
    }

    /// The notification level in force for `channel` of `session`: the
    /// user's choices, then the admin's defaults (D-232).
    pub fn notify_level(&self, session: SessionId, channel: ChannelId, cx: &App) -> Level {
        self.level_of(session, cx, |levels, key| {
            levels.level(key, channel, self.admin_levels(session, channel))
        })
    }

    /// The level `channel` of `session` follows without one of its own.
    pub fn inherited_level(&self, session: SessionId, channel: ChannelId, cx: &App) -> Level {
        self.level_of(session, cx, |levels, key| {
            levels.inherited(key, self.admin_levels(session, channel))
        })
    }

    fn admin_levels(&self, session: SessionId, channel: ChannelId) -> AdminLevels {
        AdminLevels {
            server: self
                .policies
                .get(&session)
                .map(|p| p.notification_default)
                .unwrap_or_default(),
            channel: self
                .channel(session, channel)
                .map(|c| c.notification_default)
                .unwrap_or_default(),
        }
    }

    fn level_of(
        &self,
        session: SessionId,
        cx: &App,
        ask: impl FnOnce(&NotifyLevels, &str) -> Level,
    ) -> Level {
        let levels = self.notify_levels.read(cx);
        match self.server_key(session, cx) {
            Some(key) => ask(levels, key),
            None => levels.global(),
        }
    }

    /// The mute of `channel` of `session` that holds now.
    pub fn muted(&self, session: SessionId, channel: ChannelId, cx: &App) -> Option<Mute> {
        let key = self.server_key(session, cx)?;
        self.notify_levels.read(cx).muted(key, channel)
    }

    /// `session`'s unread state as the user's mutes and levels leave it.
    pub fn unread_counts(&self, session: SessionId, cx: &App) -> UnreadCounts {
        self.activity.read(cx).counts(session, |channel| Quiet {
            muted: self.muted(session, channel, cx).is_some(),
            nothing: self.notify_level(session, channel, cx) == Level::Nothing,
        })
    }

    /// Puts [`Self::unread_counts`] on `session`'s server tab. The deltas and
    /// the choices call it; sign-in does too, since a session's first deltas
    /// may come before its tab.
    pub fn refresh_unread(&self, session: SessionId, cx: &mut App) {
        let counts = self.unread_counts(session, cx);
        self.servers.update(cx, |s, cx| {
            if s.set_unread(session, counts.unread, counts.mentions)
                | s.set_direct(session, counts.direct)
            {
                cx.notify();
            }
        });
    }

    /// Counts every session's unread state again whenever the user's mutes
    /// or levels change, while the subscription lives.
    pub fn follow_levels(models: &Entity<Self>, cx: &mut App) -> Subscription {
        let (levels, weak) = (models.read(cx).notify_levels.clone(), models.downgrade());
        cx.observe(&levels, move |_, cx| {
            let Some(models) = weak.upgrade() else {
                return;
            };
            models.update(cx, |m, cx| {
                let entries = m.servers.read(cx).entries();
                let sessions: Vec<_> = entries.iter().filter_map(|e| e.session).collect();
                for session in sessions {
                    m.refresh_unread(session, cx);
                }
            });
        })
    }

    /// The server key of `session`: what saved choices are kept under.
    pub fn server_key<'a>(&self, session: SessionId, cx: &'a App) -> Option<&'a Arc<str>> {
        self.servers.read(cx).entry(session).map(|e| &e.key)
    }

    /// Whether `session`'s server has threads (a message may start one).
    pub fn threads_enabled(&self, session: SessionId) -> bool {
        self.policies.get(&session).is_some_and(|p| p.threads)
    }

    /// Whether `session`'s server builds link cards (read per drawn row,
    /// so no allocation).
    pub fn link_cards(&self, session: SessionId) -> bool {
        self.policies.get(&session).is_some_and(|p| p.link_cards)
    }

    /// The time zone message times are shown in.
    pub fn tz(&self) -> &TimeZone {
        &self.tz
    }

    /// Every open window measures its rows again: something every row
    /// draws by changed outside the deltas (the choice for content from
    /// other sites, UI-21).
    pub fn redraw_windows(&self, cx: &mut App) {
        for w in self.windows.values() {
            w.update(cx, |w, cx| {
                w.redraw_all();
                cx.notify();
            });
        }
    }

    /// The window entity for `key` if one exists; never creates one.
    pub fn open_window(&self, key: WindowKey) -> Option<&Entity<MessageWindow>> {
        self.windows.get(&key)
    }

    /// The window entity for `key`, created empty on first use.
    pub fn window(&mut self, key: WindowKey, cx: &mut App) -> Entity<MessageWindow> {
        let tz = self.tz.clone();
        self.windows
            .entry(key)
            .or_insert_with(|| cx.new(|_| MessageWindow::new(key, tz)))
            .clone()
    }

    fn is_ended(&self, s: SessionId) -> bool {
        s.get() <= self.floor || self.ended.contains(&s)
    }

    fn remember_ended(&mut self, s: SessionId) {
        self.ended.push(s);
        if self.ended.len() > ENDED_KEPT {
            // Keep the newest; everything up to the oldest dropped id is
            // covered by the floor (session ids only grow).
            self.ended.sort_unstable();
            let cut = self.ended.len() - ENDED_KEPT;
            if let Some(last) = self.ended.drain(..cut).next_back() {
                self.floor = self.floor.max(last.get());
            }
        }
    }

    /// Applies one group: whole, in order, then one notify per changed
    /// entity.
    pub fn apply_group(&mut self, group: DeltaGroup, cx: &mut App) -> Applied {
        let session = group.session_id;
        if self.is_ended(session) {
            return Applied {
                dropped: true,
                ..Applied::default()
            };
        }
        let mut out = Applied::default();
        let mut touched: Vec<WindowKey> = Vec::new();
        // The participants are rebuilt once per group, when the roster, the
        // tree or the names they show changed.
        let mut voice = false;
        let mut names = false;
        let mut pins = false;
        let mut calls = false;
        for delta in &group.deltas {
            match &delta.kind {
                DeltaKind::VoiceRosterChanged { roster, resyncs } => {
                    let known = self.rosters.entry(session).or_default();
                    known.set(session, Arc::clone(roster));
                    known.set_resyncs(*resyncs);
                    voice = true;
                    // Who is in a DM's call is part of what the DM shows.
                    calls = true;
                }
                DeltaKind::VoiceRoomsChanged { rooms } => {
                    self.rooms.insert(session, Arc::clone(rooms));
                    voice = true;
                }
                DeltaKind::CallsChanged { .. } => {
                    calls |= self.calls.update(cx, |c, _| c.apply(delta));
                }
                DeltaKind::ChannelTreeChanged { .. } | DeltaKind::ChannelRemoved { .. } => {
                    voice = true;
                    names = true;
                    match &delta.kind {
                        DeltaKind::ChannelTreeChanged { channels } => {
                            self.channels.insert(session, Arc::clone(channels));
                        }
                        DeltaKind::ChannelRemoved { channel } => {
                            if let Some(list) = self.channels.get_mut(&session) {
                                *list = list.iter().filter(|c| c.id != *channel).cloned().collect();
                            }
                        }
                        _ => {}
                    }
                    out.tree |= self.tree.update(cx, |t, _| t.apply(delta));
                    if let DeltaKind::ChannelRemoved { channel } = &delta.kind {
                        if let Some(w) = self.windows.remove(&WindowKey(*channel)) {
                            drop(w);
                        }
                        self.drafts
                            .update(cx, |d, _| d.channel_removed(session, *channel));
                        out.activity |= self.activity.update(cx, |a, _| a.apply(delta));
                        let gone = match self.direct.read(cx).entry(session, *channel) {
                            Some(dm) if dm.row.is_group => GonePlace::Group,
                            Some(_) => GonePlace::Dm,
                            None => GonePlace::Channel,
                        };
                        // Leave the channel before observers of the tree
                        // look for it (the shell then opens the first one).
                        self.navigator.update(cx, |n, cx| {
                            if n.channel_removed(session, *channel, gone) {
                                cx.notify();
                            }
                        });
                    }
                }
                DeltaKind::ThreadsChanged { threads } => {
                    self.threads.update(cx, |t, cx| {
                        t.set(session, Arc::clone(threads));
                        cx.notify();
                    });
                }
                DeltaKind::PoliciesChanged { policies } => {
                    let cards = self.link_cards(session) != policies.link_cards;
                    // Whether a channel takes messages follows these two.
                    let held = self.policies(session);
                    out.tree |= held.voice_text_chat != policies.voice_text_chat
                        || held.new_member_wait_until_ms != policies.new_member_wait_until_ms;
                    let level = held.notification_default;
                    self.policies.insert(session, Arc::clone(policies));
                    if level != policies.notification_default {
                        self.notify_levels.update(cx, |_, cx| cx.notify());
                    }
                    // Embeds under messages follow the link-card switch.
                    if cards {
                        for (key, w) in &self.windows {
                            w.update(cx, |w, _| w.redraw_all());
                            if !touched.contains(key) {
                                touched.push(*key);
                            }
                        }
                    }
                }
                DeltaKind::PinsChanged { channel } => {
                    self.pins.update(cx, |p, _| p.changed(session, *channel));
                    pins = true;
                }
                DeltaKind::SessionEnded => {
                    out.ended = true;
                    self.pins.update(cx, |p, _| p.session_ended(session));
                    self.threads.update(cx, |t, cx| {
                        t.session_ended(session);
                        cx.notify();
                    });
                    self.policies.remove(&session);
                    self.channels.remove(&session);
                    voice |= self.rosters.remove(&session).is_some();
                    voice |= self.rooms.remove(&session).is_some();
                    calls |= self.calls.update(cx, |c, _| c.apply(delta));
                    self.voice.update(cx, |v, _| v.session_ended(session));
                    out.tree |= self.tree.update(cx, |t, _| t.apply(delta));
                    out.members |= self.members.update(cx, |m, _| m.apply(delta));
                    out.activity |= self.activity.update(cx, |a, _| a.apply(delta));
                    out.dms |= self.direct.update(cx, |d, _| d.apply(delta));
                    out.requests |= self.requests.update(cx, |r, _| r.apply(delta));
                    for (key, w) in &self.windows {
                        if w.update(cx, |w, _| w.apply(delta)) && !touched.contains(key) {
                            touched.push(*key);
                        }
                    }
                }
                DeltaKind::MembersSnapshot { .. }
                | DeltaKind::MemberChanged { .. }
                | DeltaKind::MemberRemoved { .. }
                | DeltaKind::PresenceChanged { .. }
                | DeltaKind::RolesChanged { .. }
                | DeltaKind::TimeoutsChanged { .. } => {
                    let changed = self.members.update(cx, |m, _| m.apply(delta));
                    out.members |= changed;
                    voice |= changed;
                }
                DeltaKind::UnreadChanged { .. } | DeltaKind::TypingChanged { .. } => {
                    out.activity |= self.activity.update(cx, |a, _| a.apply(delta));
                }
                DeltaKind::DmsChanged { .. } => {
                    out.activity |= self.activity.update(cx, |a, _| a.apply(delta));
                    out.dms |= self.direct.update(cx, |d, _| d.apply(delta));
                }
                DeltaKind::DmRequestsChanged { .. } => {
                    out.requests |= self.requests.update(cx, |r, _| r.apply(delta));
                }
                kind => {
                    if let Some(key) = kind.window() {
                        let w = self.window(key, cx);
                        if w.update(cx, |w, _| w.apply(delta)) && !touched.contains(&key) {
                            touched.push(key);
                        }
                    }
                }
            }
        }
        if names {
            self.refresh_channel_names(cx);
        }
        if calls {
            self.check_failed_ring(cx);
            self.calls.update(cx, |_, cx| cx.notify());
        }
        if pins {
            self.pins.update(cx, |_, cx| cx.notify());
        }
        if voice {
            out.tree |= self.refresh_voice(cx);
            self.refresh_call(cx);
        }
        if out.tree {
            self.tree.update(cx, |_, cx| cx.notify());
        }
        if out.members {
            self.members.update(cx, |_, cx| cx.notify());
        }
        if out.dms {
            self.direct.update(cx, |_, cx| cx.notify());
        }
        if out.requests {
            self.requests.update(cx, |_, cx| cx.notify());
        }
        if (out.dms || out.activity) && !out.ended {
            self.observe_dms(session, cx);
        }
        if out.activity {
            self.activity.update(cx, |_, cx| cx.notify());
        }
        // A channel's own default level may have changed with its row.
        if (out.activity || names) && !out.ended {
            self.refresh_unread(session, cx);
        }
        for key in &touched {
            if let Some(w) = self.windows.get(key) {
                w.update(cx, |_, cx| cx.notify());
            }
        }
        out.windows = touched.len();
        if out.ended {
            self.remember_ended(session);
            self.windows.clear();
            self.drafts.update(cx, |d, _| d.session_ended(session));
            self.servers.update(cx, |s, cx| {
                if s.session_ended(session) {
                    cx.notify();
                }
            });
            self.navigator.update(cx, |n, cx| {
                if n.session_ended(session) {
                    cx.notify();
                }
            });
            (self.on_ended)(session);
        }
        out
    }
}

impl ViewModels {
    /// Checks `session`'s DM list against its tabs: a DM whose unread or
    /// mentions rose gets its tab back, a DM that left loses it.
    fn observe_dms(&mut self, session: SessionId, cx: &mut App) {
        let activity = self.activity.read(cx);
        let list: Vec<(ChannelId, u32)> = self
            .direct
            .read(cx)
            .entries(session)
            .iter()
            .map(|e| {
                let (unread, mentions) = activity.unread(session, e.id());
                (e.id(), unread.saturating_add(mentions))
            })
            .collect();
        self.navigator.update(cx, |n, cx| {
            if n.observe_dms(session, &list) {
                cx.notify();
            }
        });
    }

    /// Rebuilds the tree's voice participants from its session's roster,
    /// the member names and who speaks in the held call; a session with no
    /// roster has nobody in voice. Returns whether the tree changed (the
    /// caller notifies).
    fn refresh_voice(&mut self, cx: &mut App) -> bool {
        let Some(session) = self.tree.read(cx).session() else {
            return false;
        };
        let people = match self.rosters.get(&session) {
            Some(roster) => {
                let members = self.members.read(cx);
                let known = members.session() == Some(session);
                let name = |u: UserId| {
                    known
                        .then(|| members.members().iter().find(|m| m.user == u))
                        .flatten()
                        .map(|m| Arc::clone(&m.name))
                };
                let speaking = self.voice.read(cx).speaking(session);
                let mut people = roster.participants(name, &speaking);
                let identity = self.voice.read(cx).identity(session);
                let me = self.me(session, cx);
                if let Some(here) = identity.channel().and_then(|c| people.get_mut(&c)) {
                    for p in here {
                        p.shield = identity.shield(p.user, me);
                    }
                }
                people
            }
            None => HashMap::new(),
        };
        let rooms = self.rooms.get(&session).cloned().unwrap_or_default();
        self.tree
            .update(cx, |t, _| t.set_voice(people) | t.set_voice_rooms(rooms))
    }

    /// Keeps the voice channel names and the AFK channels of the tree's session for the panel.
    fn refresh_channel_names(&mut self, cx: &mut App) {
        let tree = self.tree.read(cx);
        let Some(session) = tree.session() else {
            return;
        };
        let names: HashMap<ChannelId, Arc<str>> = tree
            .groups()
            .iter()
            .flat_map(|g| g.channels.iter())
            .filter(|c| c.kind == ChannelKind::Voice)
            .map(|c| (c.id, Arc::clone(&c.name)))
            .collect();
        let afk = tree
            .groups()
            .iter()
            .flat_map(|g| g.channels.iter())
            .filter(|c| c.kind == ChannelKind::Voice && c.voice.afk)
            .map(|c| c.id)
            .collect();
        self.voice.update(cx, |v, cx| {
            if v.set_channel_names(session, names) | v.set_afk_channels(session, afk) {
                cx.notify();
            }
        });
    }

    /// Takes a moderator's mute or deafen of the user, and who else is in
    /// the call, from the call's session roster.
    fn refresh_call(&mut self, cx: &mut App) {
        let moderation = self.moderation_now(cx);
        let (others, resyncs) = self
            .voice
            .read(cx)
            .view()
            .place
            .and_then(|(session, channel)| {
                let me = self.me(session, cx);
                Some(self.rosters.get(&session)?.others(channel, me))
            })
            .unwrap_or_default();
        self.voice.update(cx, |v, cx| {
            if v.set_moderation(moderation) | v.set_others(others, resyncs) {
                cx.notify();
            }
        });
    }

    fn moderation_now(&self, cx: &App) -> Moderation {
        let CallStatus::Held { owner, .. } = self.voice.read(cx).status() else {
            return Moderation::default();
        };
        let Some(roster) = self.rosters.get(&owner.session_id) else {
            return Moderation::default();
        };
        self.me(owner.session_id, cx)
            .and_then(|me| roster.row(me))
            .filter(|r| r.channel_id == owner.channel)
            .map_or_else(Moderation::default, |r| Moderation {
                muted: r.server_muted,
                deafened: r.server_deafened,
            })
    }

    fn me(&self, session: SessionId, cx: &App) -> Option<UserId> {
        self.servers
            .read(cx)
            .entries()
            .iter()
            .find(|e| e.session == Some(session))
            .and_then(|e| e.user)
    }

    /// Takes the client's call status at `now`: the voice panel and the
    /// speaking rings follow it. The tree is rebuilt only when a ring
    /// changes.
    pub fn set_call_status(&mut self, status: CallStatus, now: Instant, cx: &mut App) {
        // The rings and shields of the channel tree.
        let marks = |m: &Self, cx: &App| {
            let voice = m.voice.read(cx);
            (m.tree.read(cx).session()).map(|s| (voice.speaking(s), voice.identity(s)))
        };
        let before = marks(self, cx);
        if self.voice.update(cx, |v, _| v.set_status(status, now)) {
            self.voice.update(cx, |_, cx| cx.notify());
        }
        self.check_failed_ring(cx);
        if marks(self, cx) != before && self.refresh_voice(cx) {
            self.tree.update(cx, |_, cx| cx.notify());
        }
        self.refresh_call(cx);
    }

    /// Forgets a ring that never went out once the user left that call or
    /// somebody came.
    fn check_failed_ring(&self, cx: &mut App) {
        let Some((session, dm)) = self.calls.read(cx).failed() else {
            return;
        };
        let alone = matches!(
            self.dm_call(session, dm, cx),
            DmCallView::Unanswered(_) | DmCallView::Outgoing { .. }
        );
        if !alone {
            self.calls.update(cx, |c, _| c.forget_failed());
        }
    }

    /// What the DM `channel` of `session` shows of its call.
    pub fn dm_call(&self, session: SessionId, channel: ChannelId, cx: &App) -> DmCallView {
        let direct = self.direct.read(cx);
        let Some(dm) = direct.entry(session, channel) else {
            return DmCallView::None;
        };
        self.calls.read(cx).view(
            session,
            &dm.row,
            self.me(session, cx),
            self.rosters.get(&session),
            self.voice.read(cx).status(),
        )
    }

    /// `user`'s row in the voice channels of `session`.
    pub fn voice_row(
        &self,
        session: SessionId,
        user: UserId,
    ) -> Option<&owncord_client::types::VoiceStateRow> {
        self.rosters.get(&session)?.row(user)
    }

    /// The username of `user` on `session`'s server: unique there, unlike
    /// a nickname, which can be anybody's.
    pub fn username(&self, session: SessionId, user: UserId, cx: &App) -> Option<Arc<str>> {
        let members = self.members.read(cx);
        let member = (members.session() == Some(session))
            .then(|| members.members().iter().find(|m| m.user == user))
            .flatten()
            .map(|m| Arc::clone(&m.row.username));
        member.or_else(|| {
            self.direct
                .read(cx)
                .entries(session)
                .iter()
                .flat_map(|e| e.row.peers.iter())
                .find(|p| p.id == user)
                .map(|p| Arc::clone(&p.username))
        })
    }

    /// The Room Info block: the voice channel the user is in, while the tree
    /// shows its server.
    pub fn room_info(&self, cx: &App) -> Option<RoomInfo> {
        let voice = self.voice.read(cx);
        let session = voice.place()?.0;
        let roster = self.rosters.get(&session)?;
        room_info(self.tree.read(cx), roster, voice, self.me(session, cx))
    }

    /// What the user may do to `user` in the voice channel they are in on
    /// the server whose tree shows.
    pub fn voice_moderation(&self, user: UserId, cx: &App) -> VoiceModeration {
        let tree = self.tree.read(cx);
        tree.session()
            .and_then(|s| self.rosters.get(&s))
            .and_then(|r| r.row(user))
            .map(|row| voice_moderation(tree, row))
            .unwrap_or_default()
    }

    /// A moderator's mute or deafen of the user in the held call, from the
    /// server's row.
    pub fn moderation(&self, cx: &App) -> Moderation {
        self.voice.read(cx).moderation()
    }

    /// The user bar's mic button at `now`: the controls to send, in order.
    /// A press over the toggle budget, or on a microphone that is not the
    /// user's to open, does nothing.
    pub fn toggle_mute(&mut self, now: Instant, cx: &mut App) -> Vec<VoiceControl> {
        self.voice.update(cx, |v, cx| {
            let moderation = v.moderation();
            if v.own_mic().locked() || !v.allow_toggle(now) {
                return Vec::new();
            }
            let out = v.controls_mut().toggle_mute(moderation);
            cx.notify();
            out
        })
    }

    /// The user bar's deafen button at `now`: the controls to send, in
    /// order. A press over the toggle budget does nothing.
    pub fn toggle_deafen(&mut self, now: Instant, cx: &mut App) -> Vec<VoiceControl> {
        self.voice.update(cx, |v, cx| {
            let moderation = v.moderation();
            if moderation.deafened || !v.allow_toggle(now) {
                return Vec::new();
            }
            let out = v.controls_mut().toggle_deafen(moderation);
            cx.notify();
            out
        })
    }
}

/// Starts the event pump: waits for wakes from the client's accumulator and
/// applies whole groups to `models` in budgeted turns (section 3.2). The
/// returned task owns the loop; dropping it stops the pump.
///
/// `after_turn` runs in the same `cx.update`, right after each turn's
/// groups were applied, so what it reads from the view models already holds
/// that turn's deltas. It also runs on a turn that applied nothing (a wake
/// from another source sharing the same [`Wake`]).
pub fn start_pump(
    models: &Entity<ViewModels>,
    deltas: Arc<SharedAccumulator>,
    wake: Arc<Wake>,
    mut after_turn: impl FnMut(&mut App) + 'static,
    cx: &mut App,
) -> Task<()> {
    let weak: WeakEntity<ViewModels> = models.downgrade();
    let pump = EventPump::new(
        Arc::new(AccumulatorSource(deltas)),
        wake,
        PumpBudget::default(),
    );
    let executor = cx.background_executor().clone();
    cx.spawn(async move |cx| {
        pump.run(
            |p| {
                let Some(models) = weak.upgrade() else {
                    return false;
                };
                cx.update(|cx| {
                    models.update(cx, |m, cx| {
                        p.turn(|g| {
                            m.apply_group(g, cx);
                        });
                    });
                    after_turn(cx);
                });
                true
            },
            move |d: Duration| executor.timer(d),
        )
        .await;
    })
}
