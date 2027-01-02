//! One delta group from the pump into the entities it changes.

use std::sync::Arc;
use std::time::Instant;

use gpui::App;
use owncord_client::types::{
    ChannelId, Delta, DeltaGroup, DeltaKind, EmojiRow, RosterCounts, ServerPolicies, SessionId,
    VoiceStateRow, WindowKey,
};

use super::ViewModels;
use crate::navigator::GonePlace;

/// One group on its way through the view models.
struct Round {
    session: SessionId,
    /// Whether the tree, the member list and the windows are the session's.
    holds: bool,
    /// The unread revision before the group.
    unread_rev: u64,
    changed: Changed,
}

/// What a group changed: [`ViewModels::finish`] tells each entity once.
#[derive(Default)]
pub(super) struct Changed {
    tree: bool,
    members: bool,
    /// Somebody's row came or changed, shown or not.
    people: bool,
    /// Unread counters or typing, as far as the screen shows them.
    activity: bool,
    dms: bool,
    requests: bool,
    blocks: bool,
    pins: bool,
    sidebar_pins: bool,
    calls: bool,
    /// The list of channels.
    channels: bool,
    /// Who is in voice and what stands beside them: the roster, the tree or
    /// the names.
    voice: bool,
    /// What the rows of the tree show of the policies and the emoji.
    rows: bool,
    /// Whether a call may have a chat.
    chat: bool,
    windows: Vec<WindowKey>,
    /// The session ended.
    ended: bool,
}

impl Changed {
    /// A tile of the call shows something of it: it names the game somebody
    /// plays, and who of the DM is rung or missing.
    fn on_a_tile(&self) -> bool {
        self.voice || self.people || self.calls || self.dms
    }

    /// The message window `key` changed.
    pub(super) fn window(&mut self, key: WindowKey) {
        if !self.windows.contains(&key) {
            self.windows.push(key);
        }
    }
}

impl ViewModels {
    /// Applies one group: whole, in order, then one notify per changed
    /// entity. The late groups of a session that ended are dropped.
    pub fn apply_group(&mut self, group: DeltaGroup, cx: &mut App) {
        let session = group.session_id;
        if self.is_ended(session) {
            return;
        }
        let mut round = Round {
            session,
            holds: self.holds(session),
            unread_rev: self.activity.read(cx).unread_rev(),
            changed: Changed::default(),
        };
        for delta in &group.deltas {
            self.apply_delta(delta, &mut round, cx);
        }
        self.finish(round, cx);
    }

    fn apply_delta(&mut self, delta: &Delta, round: &mut Round, cx: &mut App) {
        let session = round.session;
        let changed = &mut round.changed;
        match &delta.kind {
            DeltaKind::VoiceRosterChanged { roster, counts } => {
                self.apply_roster(roster, counts, round, cx);
            }
            DeltaKind::VoiceRoomsChanged { rooms } => {
                self.kept.entry(session).or_default().rooms = Arc::clone(rooms);
                changed.voice = true;
            }
            DeltaKind::CallsChanged { .. } => {
                changed.calls |= self.calls.update(cx, |c, _| c.apply(delta));
            }
            DeltaKind::ChannelTreeChanged { channels } => {
                self.kept.entry(session).or_default().channels = Arc::clone(channels);
                self.take_drafts_in(session, channels.iter().map(|c| c.id), cx);
                self.apply_channels(delta, round, cx);
            }
            DeltaKind::ChannelRemoved { channel } => {
                self.apply_channel_removed(*channel, delta, round, cx);
            }
            DeltaKind::CategoriesChanged { .. } => self.apply_tree(delta, round, cx),
            DeltaKind::ThreadsChanged { threads } => {
                self.set_threads(session, threads, cx);
                changed.activity |= self.apply_activity(delta, cx);
            }
            DeltaKind::PoliciesChanged { policies } => {
                self.apply_policies(policies, delta, round, cx);
            }
            DeltaKind::EmojiChanged { emoji } => self.apply_emoji(emoji, round, cx),
            DeltaKind::StickersChanged { stickers } => {
                self.kept.entry(session).or_default().stickers = Arc::clone(stickers);
                self.servers.update(cx, |s, cx| {
                    s.touch();
                    cx.notify();
                });
            }
            DeltaKind::SidebarPinsChanged { .. } => {
                changed.sidebar_pins |= self.sidebar_pins.update(cx, |p, _| p.apply(delta));
            }
            DeltaKind::ModerationChanged { .. } => {
                self.moderation_signals.update(cx, |q, cx| {
                    if q.apply(delta) {
                        cx.notify();
                    }
                });
            }
            DeltaKind::PinsChanged { channel } => {
                self.pins.update(cx, |p, _| p.changed(session, *channel));
                changed.pins = true;
            }
            DeltaKind::SessionEnded => self.apply_session_ended(delta, round, cx),
            DeltaKind::MembersSnapshot { .. }
            | DeltaKind::MemberChanged { .. }
            | DeltaKind::MemberRemoved { .. }
            | DeltaKind::PresenceChanged { .. }
            | DeltaKind::RolesChanged { .. }
            | DeltaKind::TimeoutsChanged { .. } => self.apply_members(delta, round, cx),
            DeltaKind::UnreadChanged { .. }
            | DeltaKind::TypingChanged { .. }
            | DeltaKind::SlowModeStarted { .. } => {
                changed.activity |= self.apply_activity(delta, cx);
            }
            DeltaKind::DmsChanged { dms } => {
                self.take_drafts_in(session, dms.iter().map(|dm| dm.id), cx);
                changed.activity |= self.apply_activity(delta, cx);
                changed.dms |= self.direct.update(cx, |d, _| d.apply(delta));
            }
            DeltaKind::DmRequestsChanged { .. } | DeltaKind::DmInboxChanged { .. } => {
                changed.requests |= self.requests.update(cx, |r, _| r.apply(delta));
            }
            DeltaKind::BlocksChanged { .. } => {
                changed.blocks |= self.blocks.update(cx, |b, _| b.apply(delta));
                if round.holds {
                    self.fold_blocked(session, changed, cx);
                }
            }
            _ => self.apply_messages(delta, round, cx),
        }
    }

    fn apply_roster(
        &mut self,
        roster: &Arc<[VoiceStateRow]>,
        counts: &RosterCounts,
        round: &mut Round,
        cx: &App,
    ) {
        let kept = self.kept.entry(round.session).or_default();
        let known = kept.roster.get_or_insert_default();
        known.set(round.session, Arc::clone(roster));
        known.set_counts(counts.clone());
        round.changed.voice = true;
        // Who is in a DM's call is part of what the DM shows.
        round.changed.calls |= self.on_screen(round.session, cx);
    }

    fn apply_tree(&mut self, delta: &Delta, round: &mut Round, cx: &mut App) {
        if round.holds {
            round.changed.tree |= self.shown_tree.update(cx, |t, _| t.apply(delta));
        } else {
            let rest = self.rest.entry(round.session).or_default();
            rest.tree.apply(delta);
        }
    }

    /// Another list of channels: the tree, and what follows its rows.
    fn apply_channels(&mut self, delta: &Delta, round: &mut Round, cx: &mut App) {
        round.changed.channels = true;
        round.changed.voice = true;
        round.changed.chat = true;
        self.apply_tree(delta, round, cx);
    }

    fn apply_channel_removed(
        &mut self,
        channel: ChannelId,
        delta: &Delta,
        round: &mut Round,
        cx: &mut App,
    ) {
        let session = round.session;
        if let Some(kept) = self.kept.get_mut(&session) {
            let left = kept.channels.iter().filter(|c| c.id != channel);
            kept.channels = left.cloned().collect();
        }
        self.apply_channels(delta, round, cx);
        if round.holds {
            self.windows.remove(&WindowKey(channel));
        }
        self.drafts
            .update(cx, |d, _| d.channel_removed(session, channel));
        round.changed.activity |= self.apply_activity(delta, cx);
        let gone = match self.direct.read(cx).entry(session, channel) {
            Some(dm) if dm.row.is_group => GonePlace::Group,
            Some(_) => GonePlace::Dm,
            None => GonePlace::Channel,
        };
        // The server gives no reason for the end of a call in a group that the
        // user is taken out of.
        let in_call = gone == GonePlace::Group
            && (self.voice.read(cx)).was_in(session, channel, Instant::now());
        // Leave the channel before observers of the tree look for it (the
        // shell then opens the first one).
        self.navigator.update(cx, |n, cx| {
            if n.channel_removed(session, channel, gone, in_call) {
                cx.notify();
            }
        });
    }

    fn apply_policies(
        &mut self,
        policies: &Arc<ServerPolicies>,
        delta: &Delta,
        round: &mut Round,
        cx: &mut App,
    ) {
        let moved = self.policies_changed(round.session, policies, cx);
        let changed = &mut round.changed;
        changed.rows |= moved.rows;
        changed.chat |= moved.chat;
        changed.sidebar_pins |= self.sidebar_pins.update(cx, |p, _| p.apply(delta));
        // Embeds under messages follow the link-card switch.
        if moved.cards && round.holds {
            self.redraw_rows(changed, cx);
        }
    }

    fn apply_emoji(&mut self, emoji: &Arc<[Arc<EmojiRow>]>, round: &mut Round, cx: &mut App) {
        self.kept.entry(round.session).or_default().emoji = Some(Arc::clone(emoji));
        round.changed.rows = true;
        // A shortcode in a message or a reaction turns into its picture, or
        // back into text.
        if round.holds {
            self.redraw_rows(&mut round.changed, cx);
        }
    }

    /// Every open window measures its rows again.
    fn redraw_rows(&self, changed: &mut Changed, cx: &mut App) {
        for (key, w) in &self.windows {
            w.update(cx, |w, _| w.redraw_all());
            changed.window(*key);
        }
    }

    fn apply_members(&mut self, delta: &Delta, round: &mut Round, cx: &mut App) {
        let shown = self.members_changed(round.session, delta, cx);
        round.changed.people = true;
        round.changed.members |= shown.list;
        round.changed.voice |= shown.voice;
    }

    /// Everything else is about the messages of one window.
    fn apply_messages(&mut self, delta: &Delta, round: &mut Round, cx: &mut App) {
        if let Some(key) = delta.kind.window().filter(|_| round.holds) {
            let w = self.window(key, cx);
            if w.update(cx, |w, _| w.apply(delta)) {
                round.changed.window(key);
            }
        }
    }

    /// The session is over: everything lets go of it. Its tab goes at the
    /// end of the round ([`Self::session_over`]).
    fn apply_session_ended(&mut self, delta: &Delta, round: &mut Round, cx: &mut App) {
        let (session, holds) = (round.session, round.holds);
        let changed = &mut round.changed;
        changed.ended = true;
        self.moderation_signals.update(cx, |q, _| q.apply(delta));
        self.pins.update(cx, |p, _| p.session_ended(session));
        changed.sidebar_pins |= self.sidebar_pins.update(cx, |p, _| p.apply(delta));
        self.threads.update(cx, |t, cx| {
            t.session_ended(session);
            cx.notify();
        });
        // Somebody may have been in voice there.
        changed.voice |= self.kept.remove(&session).is_some();
        changed.calls |= self.calls.update(cx, |c, _| c.apply(delta));
        self.voice.update(cx, |v, _| v.session_ended(session));
        if holds {
            self.held = None;
            changed.tree |= self.shown_tree.update(cx, |t, _| t.apply(delta));
            changed.members |= self.shown_members.update(cx, |m, _| m.apply(delta));
        }
        self.rest.remove(&session);
        changed.activity |= self.apply_activity(delta, cx);
        changed.dms |= self.direct.update(cx, |d, _| d.apply(delta));
        changed.requests |= self.requests.update(cx, |r, _| r.apply(delta));
        changed.blocks |= self.blocks.update(cx, |b, _| b.apply(delta));
        for (key, w) in self.windows.iter().filter(|_| holds) {
            if w.update(cx, |w, _| w.apply(delta)) {
                changed.window(*key);
            }
        }
    }

    /// Tells each entity that changed, once. The order counts: the tree has
    /// who is in voice before it is told, it and the lists are told before
    /// the unread counts are taken again, and the end of the session comes
    /// last.
    fn finish(&mut self, mut round: Round, cx: &mut App) {
        let session = round.session;
        let changed = &mut round.changed;
        if changed.channels || changed.dms {
            self.set_channel_names(session, cx);
        }
        if changed.people {
            self.follow_own_name(session, cx);
            self.follow_ready(session, cx);
        }
        if changed.voice || changed.calls {
            self.check_failed_ring(cx);
        }
        if changed.calls {
            self.calls.update(cx, |_, cx| cx.notify());
        }
        if changed.chat {
            self.call_grid.update(cx, |_, cx| cx.notify());
            self.refresh_chat_shown(cx);
        }
        self.tell_pins(changed, cx);
        if changed.voice {
            changed.tree |= self.refresh_voice(cx);
            self.refresh_call(cx);
        }
        if changed.on_a_tile() {
            self.refresh_call_grid(cx);
        }
        // The tree's observers index the names rows show, emoji included.
        if changed.tree || changed.rows {
            self.shown_tree.update(cx, |t, cx| {
                if changed.rows {
                    t.rows_changed();
                }
                cx.notify();
            });
            // A channel list can turn the channel on screen into a forum.
            self.refresh_chat_shown(cx);
        }
        if changed.members {
            self.shown_members.update(cx, |m, cx| {
                m.regroup();
                cx.notify();
            });
        }
        if changed.dms {
            self.direct.update(cx, |_, cx| cx.notify());
        }
        if changed.requests {
            self.requests.update(cx, |_, cx| cx.notify());
        }
        if changed.blocks {
            self.blocks.update(cx, |_, cx| cx.notify());
            self.refresh_call_grid(cx);
        }
        self.finish_unread(&round, cx);
        for key in &round.changed.windows {
            if let Some(w) = self.windows.get(key) {
                w.update(cx, |_, cx| cx.notify());
            }
        }
        if round.changed.ended {
            self.session_over(session, round.holds, cx);
        }
    }

    /// The counters, and the DM tabs and the server tab that show them.
    fn tell_pins(&self, changed: &Changed, cx: &mut App) {
        if changed.pins {
            self.pins.update(cx, |_, cx| cx.notify());
        }
        if changed.sidebar_pins {
            self.sidebar_pins.update(cx, |_, cx| cx.notify());
        }
    }

    fn finish_unread(&mut self, round: &Round, cx: &mut App) {
        let (session, changed) = (round.session, &round.changed);
        // Typing and read pointers count nothing.
        let counted = self.activity.read(cx).unread_rev() != round.unread_rev;
        if (changed.dms || counted) && !changed.ended {
            self.observe_dms(session, cx);
        }
        if changed.activity {
            self.activity.update(cx, |_, cx| cx.notify());
        }
        // A channel's own default level may have changed with its row.
        if (counted || changed.channels) && !changed.ended {
            self.refresh_unread(session, cx);
        }
    }

    /// Nothing of `session` follows any more: its drafts and its tab go, and
    /// the client may let go of it.
    fn session_over(&mut self, session: SessionId, holds: bool, cx: &mut App) {
        self.remember_ended(session);
        if holds {
            self.windows.clear();
        }
        self.drafts.update(cx, |d, _| d.session_ended(session));
        self.places.update(cx, |p, _| p.session_ended(session));
        if !(self.servers).update(cx, |s, _| s.stays_for_the_next(session)) {
            self.close_tab(session, cx);
        }
        (self.on_ended)(session);
    }
}
