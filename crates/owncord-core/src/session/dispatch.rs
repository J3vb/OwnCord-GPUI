//! What a frame from the server does.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use owncord_proto::payloads::{
    ActivityEntry, AuthError, AuthOk, ChannelActivity, ChannelCreate, ChannelDelete, ChannelUpdate,
    ChatBulkDeleted, ChatDeleted, ChatEdited, ChatForwardOk, ChatMessage, ChatPinned, ChatSendOk,
    DmChannelClose, DmChannelOpen, ErrorFrame, ForumPostCreateOk, MemberBan, MemberJoin,
    MemberTimeouts, MemberUpdate, MemberUpdateBatch, MentionCount, MessageLinkPreviews,
    PollCreateOk, PollEndOk, PollUpdate, PollVoteOk, Presence, PresenceBatch, ReactionUpdate,
    ReadState, Ready, ReplaySource, RolesUpdate, ServerRestart, ThreadChanged, ThreadCreateOk,
    ThreadDeleted, ThreadFollowOk, ThreadFollowUpdate, ThreadUpdateOk, Typing, UserUpdate,
    VoiceConfig, VoiceDisconnected, VoiceE2eeAnnounceIn, VoiceE2eeOfferIn, VoiceLeft, VoiceMoved,
    VoiceRosterFrame, VoiceSpeaking, VoiceStateFrame, VoiceTokenFrame, VoiceWatching,
};
use owncord_proto::{Envelope, PROTOCOL_EPOCH, RequestId, ServerMsgType, WsErrorCode};
use owncord_text::is_blank;
use tokio::time::Instant;

use super::{
    AttemptCtx, AttemptEnd, ConnectionState, Inbound, JOIN_REFUSAL_CODES, Live,
    MAX_THREAD_FOCUS_WAIT, Phase, RestartPlan, Task, VoiceSignal, bump, call_frames, decode,
    healthy, new_request_id, server_frames, write,
};
use crate::alerts::LiveAlert;
use crate::connection::{SeqVerdict, gap_delay, jitter};
use crate::delta::WindowKey;
use crate::error::TerminalReason;
use crate::members::ReadyMembers;
use crate::outbox::Delivery;
use crate::rows::clean_name;
use crate::state::Me;

/// Whether `env` is a voice change the server replayed out of order: after a
/// resume it sends those of the user's own room last, under their old `seq`.
/// One is news when it came after what this attempt asked from and after the
/// last voice frame of the same user. Notes every voice frame it sees.
pub(super) fn late_voice_frame(env: &Envelope<'_>, seq: u64, ctx: &mut AttemptCtx) -> bool {
    let user = match env.server_type() {
        Some(ServerMsgType::VoiceState) => env.decode().map(|s: VoiceStateFrame| s.0.user_id),
        Some(ServerMsgType::VoiceLeave) => env.decode().map(|l: VoiceLeft| l.user_id),
        _ => return false,
    };
    let Ok(user) = user else {
        return false;
    };
    let last = ctx.voice_seqs.entry(user).or_insert(ctx.asked_from);
    let newer = seq > *last;
    *last = seq.max(*last);
    ctx.replayed && newer
}

impl Task {
    // ----- inbound ---------------------------------------------------------

    pub(super) fn on_inbound(
        &mut self,
        msg: Inbound,
        live: &Live,
        ctx: &mut AttemptCtx,
    ) -> Option<AttemptEnd> {
        if matches!(msg, Inbound::Activity | Inbound::Text(..)) {
            self.note_heard(ctx);
        }
        match msg {
            Inbound::Activity => None,
            Inbound::Closed | Inbound::Failed => Some(AttemptEnd::Dropped {
                healthy: healthy(ctx),
            }),
            Inbound::Text(text, _queued) => self.on_frame(&text, live, ctx),
        }
    }

    /// Notes when the server was last heard. Not before this attempt told the
    /// orchestrator that it is back, which counts the absence from here; nor
    /// just after the PC slept, when a frame can still be from before that.
    fn note_heard(&mut self, ctx: &AttemptCtx) {
        let now = self.clock.now_ms();
        let since_tick = Duration::from_millis(now.saturating_sub(ctx.last_tick_wall));
        let awake = since_tick <= self.cfg.heartbeat + self.cfg.wake_gap
            && (ctx.wake_at).is_none_or(|at| at.elapsed() >= self.cfg.wake_deadline);
        if awake && !self.marks_held {
            self.heard_ms = Some(now);
        }
    }

    /// How long the server was not heard, time asleep included.
    fn away(&self) -> Duration {
        self.heard_ms.map_or(Duration::ZERO, |heard| {
            Duration::from_millis(self.clock.now_ms().saturating_sub(heard))
        })
    }

    pub(super) fn on_frame(
        &mut self,
        text: &str,
        live: &Live,
        ctx: &mut AttemptCtx,
    ) -> Option<AttemptEnd> {
        let Ok(env) = Envelope::parse(text) else {
            // Unreadable: it may have been sequenced. Ask for full state.
            if matches!(ctx.phase, Phase::Connected(_)) {
                bump(&self.counters.decode_failures);
                self.full_state_owed = true;
                self.arm_gap(ctx);
            }
            return None;
        };
        if ctx.phase == Phase::AwaitingAuth {
            return self.on_pre_auth(&env, live, ctx);
        }
        if let Some(seq) = env.seq {
            if ctx.cseq.observe(env.cseq) {
                // The server resyncs a socket after a lost frame anyway;
                // asking for full state makes that explicit.
                bump(&self.counters.cseq_gaps);
                self.full_state_owed = true;
                self.arm_gap(ctx);
            }
            let late = late_voice_frame(&env, seq, ctx);
            if self.seq.check(seq) == SeqVerdict::Duplicate && !late {
                bump(&self.counters.duplicates);
                return None;
            }
            let end = self.dispatch(&env, live, ctx);
            self.seq.applied(seq);
            bump(&self.counters.applied);
            return end;
        }
        self.dispatch(&env, live, ctx)
    }

    pub(super) fn arm_gap(&mut self, ctx: &mut AttemptCtx) {
        if ctx.gap_at.is_some() {
            return;
        }
        let now = Instant::now();
        if self
            .last_gap
            .is_none_or(|t| now.saturating_duration_since(t) > self.cfg.gap_quiet)
        {
            self.gap_streak = 0;
        }
        self.gap_streak = self.gap_streak.saturating_add(1);
        self.last_gap = Some(now);
        ctx.gap_at = Some(now + gap_delay(&mut self.rng, self.gap_streak, self.cfg.gap_delay_unit));
    }

    pub(super) fn on_pre_auth(
        &mut self,
        env: &Envelope<'_>,
        live: &Live,
        ctx: &mut AttemptCtx,
    ) -> Option<AttemptEnd> {
        match env.server_type() {
            Some(ServerMsgType::AuthOk) => match env.decode::<AuthOk>() {
                Ok(ok) => {
                    self.on_auth_ok(&ok, live, ctx);
                    None
                }
                Err(_) => {
                    bump(&self.counters.decode_failures);
                    // The server answered and took the account: the sign-in
                    // did not time out.
                    self.first_auth = None;
                    self.full_state_owed = true;
                    Some(AttemptEnd::Unreadable)
                }
            },
            Some(ServerMsgType::AuthError) => {
                let err = env.decode::<AuthError>().ok();
                let reason = match err.as_ref().and_then(|e| {
                    (e.code() == Some(WsErrorCode::ProtocolEpochUnsupported)).then_some(e)
                }) {
                    Some(e) => TerminalReason::EpochUnsupported {
                        client: e.client_epoch.unwrap_or(PROTOCOL_EPOCH),
                        server: e.server_epoch.unwrap_or(0),
                        min: e.min_epoch.unwrap_or(0),
                    },
                    None => TerminalReason::AuthFailed,
                };
                Some(AttemptEnd::Terminal(reason))
            }
            Some(ServerMsgType::Error) => {
                let err = env.decode::<ErrorFrame>().ok()?;
                match err.code() {
                    Some(WsErrorCode::ServerBusy) => {
                        let ms = err
                            .retry_after_ms
                            .unwrap_or_else(|| self.rng.u64(2_500..=5_000));
                        let wait = Duration::from_millis(ms.min(30_000));
                        self.extend_first_auth(wait);
                        Some(AttemptEnd::Busy(wait))
                    }
                    Some(WsErrorCode::SessionReplaced) => {
                        Some(AttemptEnd::Terminal(TerminalReason::SessionReplaced))
                    }
                    Some(WsErrorCode::Banned) => Some(AttemptEnd::Terminal(TerminalReason::Banned)),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// The server is busy for `wait`: each such refusal restarts the 20 s
    /// deadline of a first sign-in, up to 70 s after its first attempt.
    pub(super) fn extend_first_auth(&mut self, wait: Duration) {
        if let Some((start, deadline)) = self.first_auth.as_mut() {
            let total = *start + self.cfg.first_auth_total;
            *deadline = (Instant::now() + wait + self.cfg.first_auth).min(total);
        }
    }

    pub(super) fn on_auth_ok(&mut self, ok: &AuthOk, live: &Live, ctx: &mut AttemptCtx) {
        ctx.phase = Phase::Connected(Instant::now());
        self.first_auth = None;
        self.wake_next_dial = false;
        let name = ok
            .user
            .display_name
            .as_deref()
            .filter(|n| !is_blank(&clean_name(n)))
            .unwrap_or(&ok.user.username);
        self.domain.set_me(Me {
            id: ok.user.id,
            name: clean_name(name),
        });
        let d = self.domain.server_mut().apply_auth_ok(ok);
        self.emit(d);
        self.signal_video_cap();
        ctx.expect_ready = ok.replay_source == ReplaySource::None;
        self.marks_held = ctx.expect_ready;
        ctx.source_unknown = ok.replay_source == ReplaySource::Unknown;
        ctx.replayed = !ctx.expect_ready && !ctx.source_unknown;
        self.replay.auth_ok(!ctx.expect_ready, self.clock.now_ms());
        if ctx.expect_ready {
            // A new seq epoch: watermark 0, duplicate filter cleared.
            self.seq.new_epoch();
        }
        // Only a `ready` that was read settles an owed `full_state`; a
        // replay leaves it owed for the next auth.
        self.full_state_owed |= ctx.expect_ready;
        // After a sign-in that could not be read, this one counts once its
        // `ready` was: the banner would blink away on every try.
        self.unreadable &= ctx.expect_ready;
        if !self.unreadable {
            self.set_connected(live);
        }
        self.presence.signed_in(
            ok.user
                .status
                .as_deref()
                .map(owncord_proto::payloads::UserStatus::from_wire),
        );
        let clears_at = (ok.user.custom_status_expires_at.as_deref())
            .and_then(|at| at.parse::<jiff::Timestamp>().ok())
            .map(|at| {
                at.as_millisecond()
                    .saturating_sub(self.domain.clock_offset_ms())
            });
        self.presence
            .clears(ok.user.custom_status.clone(), clears_at);
        self.show_own_status();
        // Step 5: a leave owed from while the socket was down, or queued to
        // the previous socket and never written, before ready.
        let unwritten = self.leaves_unwritten.swap(0, Ordering::AcqRel) > 0;
        if self.leave_owed || unwritten {
            self.leave_owed = false;
            self.queue_leave(Some(live), None);
        }
        self.post_auth_resends(live, !ctx.expect_ready);
        if !ctx.expect_ready {
            self.revalidate_all(false);
            // A resume gets no `ready`, and a `dm_request` missed while
            // away is not replayed: only the inbox has it (D-135).
            self.start_request_read();
            self.start_block_read();
            if self.lists_missing {
                self.start_list_read();
            }
            let d = self.domain.moderation_mut().connected();
            self.emit(d);
        }
    }

    /// Section 4.5 step 7, in order: `channel_focus`, `thread_focus`, then
    /// the voice step (handed to the orchestrator through
    /// [`VoiceSignal::Resumed`], which drives `voice_watch` and the E2EE
    /// re-announce through the engine), then the outbox re-sends.
    /// Last the game this device shares.
    /// With a full resync the voice step waits for `ready` (the roster comes
    /// with it), so it follows the outbox re-sends in that case.
    pub(super) fn post_auth_resends(&mut self, live: &Live, voice_now: bool) {
        for a in self.subs.after_auth_ok() {
            self.sub_action(a, Some(live));
        }
        if voice_now {
            self.signal_resumed();
        }
        let now_ms = self.server_now_ms();
        // At the same moment as the check below: the `ready` that follows
        // may correct the clock, and an entry skipped here would then
        // neither be sent nor held.
        self.hold_lapsed(now_ms);
        for id in self.domain.outbox_mut().after_auth_ok(now_ms) {
            self.emit_echo(id);
        }
        self.flush_outbox(live);
        self.game.signed_in();
        self.game
            .server_shows(self.domain.server().policies().shows_games());
        self.flush_game(live);
    }

    /// Tells the orchestrator when somebody watches or hears something else.
    pub(super) fn signal_watching(&mut self) {
        let watching = self.domain.voice_watching();
        if watching != self.watching {
            self.watching = Arc::clone(&watching);
            self.voice(VoiceSignal::Watching(watching));
        }
    }

    /// Takes what a `voice_roster` says of who watches what.
    fn watching_of_roster(&mut self, watching: Vec<VoiceWatching>) {
        if std::mem::take(&mut self.watching_anew) {
            self.domain.forget_voice_watching();
        }
        for w in watching {
            self.domain.apply_voice_watching(w);
        }
        self.signal_watching();
    }

    /// Tells the orchestrator when the server's video limit changed.
    pub(super) fn signal_video_cap(&mut self) {
        let cap = self.domain.server().policies().max_video_bitrate;
        if cap != self.video_cap {
            self.video_cap = cap;
            self.voice(VoiceSignal::VideoCap(cap));
        }
    }

    pub(super) fn signal_resumed(&mut self) {
        if let Some(me) = self.domain.me().map(|m| m.id) {
            let after_restart = std::mem::take(&mut self.restart_recovery);
            self.watching_anew = true;
            let away = self.away();
            self.voice(VoiceSignal::Resumed {
                me,
                after_restart,
                away,
            });
        }
    }

    /// Step 8: revalidate stale windows. DMs always arrive, so after a
    /// buffer replay a DM window is fetched only when it has never been;
    /// after a full resync (`full`) every window is, DMs included, because
    /// nothing was replayed.
    pub(super) fn revalidate_all(&mut self, full: bool) {
        if full {
            self.domain.frames_lost();
        } else {
            self.domain.dms_replayed();
        }
        for w in self.domain.window_keys() {
            if full
                || !self.domain.is_dm(w)
                || self.domain.needs_fetch(w)
                || self.domain.has_anchor(w)
                // Opened or read while the connection was away, or its last
                // read failed: nothing else would bring it up to date.
                || (self.subs.is_live(w)
                    && (self.domain.is_stale(w) || self.domain.is_behind(w)))
            {
                self.start_fetch(w);
            }
        }
    }

    pub(super) fn dispatch(
        &mut self,
        env: &Envelope<'_>,
        live: &Live,
        ctx: &mut AttemptCtx,
    ) -> Option<AttemptEnd> {
        let Some(kind) = env.server_type() else {
            bump(&self.counters.unknown_types);
            return None;
        };
        let next = self.rev.next();
        let decoded = match kind {
            ServerMsgType::Ready => decode(env).map(|r: Ready| {
                if std::mem::take(&mut ctx.source_unknown) {
                    self.seq.new_epoch();
                    ctx.expect_ready = true;
                }
                self.seq.settle();
                self.full_state_owed = false;
                if std::mem::take(&mut self.unreadable) {
                    self.set_connected(live);
                }
                self.counters
                    .decode_failures
                    .fetch_add(u64::from(r.skipped()), Ordering::Relaxed);
                let offset = r.server_time_ms.and_then(|t| {
                    i64::try_from(self.clock.now_ms())
                        .ok()
                        .map(|now| t.saturating_sub(now))
                });
                if let Some(offset) = offset {
                    self.replay.server_offset(offset);
                }
                let fills = self.domain.voice_identity_fills();
                let d = self.domain.apply_ready_all(
                    &r.channels,
                    r.capabilities,
                    &r.voice_states,
                    offset,
                    Some(ReadyMembers {
                        members: &r.members,
                        roles: &r.roles,
                        timeouts: r.member_timeouts.as_deref(),
                        activities: r.activities.as_deref(),
                        listening: r.listening.as_deref(),
                    }),
                    Some(&r.dm_channels),
                );
                let mut d = d;
                let wait_until = r
                    .new_member_wait_until
                    .as_deref()
                    .and_then(|t| t.parse::<jiff::Timestamp>().ok())
                    .map(|t| {
                        t.as_millisecond()
                            .saturating_sub(self.domain.clock_offset_ms())
                    });
                let server = self.domain.server_mut();
                d.extend(server.apply_new_member_wait(wait_until));
                d.extend(server.apply_categories(r.categories.as_deref().unwrap_or_default()));
                d.extend(server.apply_ready_pins(r.sidebar_pins.as_ref()));
                d.extend(server.apply_link_cards(r.capabilities.link_previews));
                d.extend(server.apply_threads(r.capabilities.threads));
                d.extend(server.apply_forums(r.capabilities.forums));
                d.extend(server.apply_games_supported(r.capabilities.game_activity));
                d.extend(server.apply_pins_supported(r.capabilities.sidebar_pins));
                d.extend(self.domain.apply_ready_threads(r.threads.as_deref()));
                self.emit(d);
                if !std::mem::replace(&mut self.clock_known, true) {
                    self.remint_outbox();
                }
                // Here the viewer has the status of all their devices
                // together, which hides an Idle: `auth_ok` said theirs.
                if !self.presence.reported()
                    && let Some(me) = self.domain.me().map(|m| m.id)
                    && let Some(status) =
                        r.members.iter().find(|m| m.id == me).and_then(|m| m.status)
                {
                    self.presence.heard(status, Instant::now());
                }
                self.show_own_status();
                self.follow_game_policy(live);
                self.ready_rooms(&r.voice_channel_sessions);
                self.warm_next
                    .get_or_insert_with(|| Instant::now() + crate::warm::WARM_SAVE_EVERY);
                self.start_list_read();
                self.start_request_read();
                self.start_block_read();
                let d = self.domain.moderation_mut().connected();
                self.emit(d);
                self.marks_held = false;
                self.send_marks(live);
                // Windows of visible panes survive a ready; repaint them.
                if let Some(me) = self.domain.me().map(|m| m.id) {
                    self.voice(VoiceSignal::Ready {
                        me,
                        roster: r.voice_states.to_vec(),
                        after_restart: self.restart_recovery,
                        complete: r.voice_states.skipped() == 0,
                        away: self.away(),
                    });
                }
                self.resignal_refilled(&fills);
                if ctx.expect_ready {
                    ctx.expect_ready = false;
                    self.signal_resumed();
                    self.revalidate_all(true);
                }
            }),
            ServerMsgType::ChatMessage => decode(env).map(|m: ChatMessage| {
                let replay = self.replay.is_replay(&m, self.clock.now_ms());
                // Read first: the acknowledged entry leaves the outbox.
                let mut skipped = match m.client_message_id {
                    Some(id) if self.file_sends.contains_key(&id) => {
                        self.domain.outbox().file_ids(id)
                    }
                    _ => Vec::new(),
                };
                skipped.retain(|id| m.attachments.iter().all(|a| a.id != *id));
                let mut d = if replay {
                    self.domain.apply_replayed_message(&m, next)
                } else {
                    self.domain.apply_chat_message(&m, next)
                };
                d.extend(self.domain.accepted_send(!replay, Instant::now()));
                self.emit(d);
                self.settle_file_sends(&skipped);
                self.send_marks(live);
                self.call_message(m.channel_id, m.user.id);
                if !replay {
                    self.alert(LiveAlert::Message(Arc::new(m)));
                }
            }),
            ServerMsgType::ReadState => decode(env).map(|r: ReadState| {
                if self.actions.read_moved(r.channel_id, r.last_read()) {
                    let d = self.domain.apply_read_state(&r);
                    self.emit(d);
                }
            }),
            ServerMsgType::MentionCount => decode(env).map(|m: MentionCount| {
                let c = m.channel_id;
                // The channel being read keeps no total; its frames are not
                // rises.
                let previous = match self.domain.unread(c) {
                    _ if self.domain.is_reading(c) => None,
                    Some(row) => Some(row.mentions),
                    None => Some(self.alert_memory.untracked_mentions(c, m.count)),
                };
                let d = self.domain.apply_mention_count(c, m.count);
                self.emit(d);
                if let Some(previous) = previous.filter(|p| *p != m.count) {
                    self.alert(LiveAlert::MentionCount {
                        channel: m.channel_id,
                        previous,
                        count: m.count,
                    });
                }
            }),
            ServerMsgType::ChannelActivity => decode(env).map(|a: ChannelActivity| {
                self.counters
                    .decode_failures
                    .fetch_add(u64::from(a.channels.skipped()), Ordering::Relaxed);
                // Judged before the counters take the entries in: an entry
                // at or below the channel's newest known message was seen.
                let domain = &self.domain;
                let fresh: Arc<[ActivityEntry]> = self
                    .alert_memory
                    .fresh_activity(&a.channels, |c| domain.unread(c).map(|r| r.last_message))
                    .into();
                let d = self.domain.apply_channel_activity(&a.channels);
                self.emit(d);
                // The server sends a hint for a channel on screen when the
                // message was stored before the focus took hold.
                for e in a.channels.iter() {
                    let w = WindowKey(e.channel_id);
                    if self.subs.is_live(w) && !self.domain.is_dm(w) {
                        self.domain.hint_activity(w, e.message_id);
                        if self.domain.take_behind(w) {
                            self.start_fetch(w);
                        }
                    }
                }
                if !fresh.is_empty() {
                    self.alert(LiveAlert::Activity(fresh));
                }
            }),
            ServerMsgType::ChatSendOk => decode(env).map(|ok: ChatSendOk| {
                let mut d = self.domain.apply_chat_send_ok(&ok, env.id, next);
                d.extend(self.domain.accepted_send(!ok.deduplicated, Instant::now()));
                self.emit(d);
                self.settle_file_sends(&ok.skipped_attachment_ids);
                self.reply_arrived(env.id);
            }),
            ServerMsgType::ChatForwardOk => {
                decode(env).map(|ok: ChatForwardOk| self.on_forwarded(&ok, env.id))
            }
            ServerMsgType::ChatEdited => decode(env).map(|e: ChatEdited| {
                let d = self.domain.apply_chat_edited(&e);
                self.emit(d);
                self.actions.edited(e.message_id);
            }),
            ServerMsgType::MessageLinkPreviews => decode(env).map(|f: MessageLinkPreviews| {
                let d = self.domain.apply_message_link_previews(&f);
                self.emit(d);
            }),
            ServerMsgType::ChatDeleted => decode(env).map(|e: ChatDeleted| {
                let d = self.domain.apply_chat_deleted(&e);
                self.emit(d);
                self.reread_dms();
                self.actions.deleted(e.message_id);
            }),
            ServerMsgType::ChatBulkDeleted => decode(env).map(|b: ChatBulkDeleted| {
                let d = self.domain.apply_chat_bulk_deleted(&b);
                self.emit(d);
                self.reread_dms();
                for id in &b.ids {
                    self.actions.deleted(*id);
                }
            }),
            ServerMsgType::ChatPinned => decode(env).map(|p: ChatPinned| {
                let d = self.domain.apply_chat_pinned(&p);
                self.emit(d);
            }),
            ServerMsgType::ReactionUpdate => {
                decode(env).map(|r: ReactionUpdate| self.on_reaction_update(&r))
            }
            ServerMsgType::PollUpdate => decode(env).map(|u: PollUpdate| self.on_poll_update(&u)),
            ServerMsgType::PollCreateOk => {
                decode(env).map(|ok: PollCreateOk| self.on_poll_created(&ok, env.id))
            }
            ServerMsgType::PollVoteOk => {
                decode(env).map(|ok: PollVoteOk| self.on_poll_voted(&ok, env.id))
            }
            ServerMsgType::PollEndOk => {
                decode(env).map(|ok: PollEndOk| self.on_poll_ended(ok, env.id))
            }
            ServerMsgType::ThreadChanged => decode(env).map(|t: ThreadChanged| {
                let d = self.domain.apply_thread_changed(&t.thread);
                self.emit(d);
            }),
            ServerMsgType::ThreadDeleted => decode(env).map(|t: ThreadDeleted| {
                for id in self.domain.outbox().ids_where(|c, _| c == t.thread_id) {
                    self.discard(id, Delivery::Discarded);
                }
                let d = self.domain.apply_thread_deleted(&t);
                self.emit(d);
                self.actions.thread_deleted(t.thread_id);
            }),
            ServerMsgType::ThreadCreateOk => decode(env).map(|ok: ThreadCreateOk| {
                let d = self.domain.apply_thread_created(&ok.thread);
                self.emit(d);
                if let Some(r) = env.id {
                    self.actions.answered(r);
                }
            }),
            ServerMsgType::ForumPostCreateOk => {
                decode(env).map(|ok: ForumPostCreateOk| self.on_post_created(env.id, ok))
            }
            ServerMsgType::ThreadUpdateOk => decode(env).map(|_: ThreadUpdateOk| {
                if let Some(r) = env.id {
                    self.actions.answered(r);
                }
            }),
            ServerMsgType::ThreadFollowOk => decode(env).map(|ok: ThreadFollowOk| {
                let d = self
                    .domain
                    .apply_thread_following(ok.thread_id, ok.following);
                self.emit(d);
                if let Some(r) = env.id {
                    self.actions.answered(r);
                }
            }),
            ServerMsgType::ThreadFollowUpdate => decode(env).map(|u: ThreadFollowUpdate| {
                let d = self.domain.apply_thread_follow(&u);
                self.emit(d);
            }),
            ServerMsgType::ChannelCreate => decode(env).map(|c: ChannelCreate| {
                let d = self.domain.apply_channel_upsert(&c.0);
                self.emit(d);
            }),
            ServerMsgType::ChannelUpdate => decode(env).map(|c: ChannelUpdate| {
                let d = self.domain.apply_channel_upsert(&c.0);
                self.emit(d);
            }),
            ServerMsgType::DmChannelOpen => decode(env).map(|o: DmChannelOpen| {
                let rejoined = o.0.is_group && !self.domain.is_open_dm(o.0.channel_id);
                let d = self.domain.apply_dm_open(&o.0);
                self.emit(d);
                // The server's fresh roster follows the open.
                if rejoined && self.domain.forget_call(o.0.channel_id) {
                    self.roster_changed();
                }
                self.send_marks(live);
            }),
            ServerMsgType::DmRequest => self.dispatch_dm_request(env),
            ServerMsgType::DmChannelClose => decode(env).map(|c: DmChannelClose| {
                // A closed 1:1 DM is still the viewer's: its call goes on
                // being told.
                let group = self.domain.dm(c.channel_id).is_some_and(|d| d.is_group);
                let d = self.domain.apply_dm_close(c.channel_id);
                self.emit(d);
                if group && self.domain.forget_call(c.channel_id) {
                    self.roster_changed();
                }
                self.call_dm_closed(c.channel_id);
            }),
            ServerMsgType::ChannelDelete => decode(env).map(|c: ChannelDelete| {
                let d = self.domain.apply_channel_delete(c.id);
                self.emit(d);
            }),
            ServerMsgType::VoiceToken => decode(env).map(|t: VoiceTokenFrame| {
                if self
                    .outstanding_join
                    .is_some_and(|(r, c)| Some(r) == env.id || c == t.channel_id)
                {
                    self.outstanding_join = None;
                }
                self.voice(VoiceSignal::Token {
                    channel: t.channel_id,
                    request: env.id,
                    url: t.url,
                    direct_url: t.direct_url.filter(|u| !u.is_empty()),
                    token: t.token,
                    key_holder: t.is_key_holder,
                });
            }),
            ServerMsgType::VoiceState => decode(env).map(|s: VoiceStateFrame| {
                self.voice_left_behind(&s.0);
                if self.domain.apply_voice_state(&s.0) {
                    self.roster_changed();
                }
                self.actions.voice_state_shown(&s.0);
                self.voice(VoiceSignal::State(s.0));
            }),
            ServerMsgType::VoiceLeave => decode(env).map(|l: VoiceLeft| {
                if self.domain.apply_voice_left(l.channel_id, l.user_id) {
                    self.roster_changed();
                }
                self.actions.voice_left(l.user_id);
                self.voice(VoiceSignal::Left {
                    channel: l.channel_id,
                    user: l.user_id,
                });
            }),
            ServerMsgType::VoiceE2eeAnnounce => decode(env).map(|a: VoiceE2eeAnnounceIn| {
                self.voice_announce(a);
            }),
            ServerMsgType::VoiceE2eeOffer => decode(env).map(|o: VoiceE2eeOfferIn| {
                if o.within_limits() {
                    self.voice(VoiceSignal::Offer(o));
                } else {
                    bump(&self.counters.voice_frames_refused);
                }
            }),
            ServerMsgType::VoiceRoster => decode(env).map(|r: VoiceRosterFrame| {
                // States, then keys, then watch sets (protocol.md
                // `voice_roster`).
                let mut changed = false;
                for s in r.states {
                    self.voice_left_behind(&s);
                    changed |= self.domain.apply_voice_state(&s);
                    self.voice(VoiceSignal::State(s));
                }
                if changed {
                    self.domain.voice_resynced();
                    self.roster_changed();
                }
                for a in r.keys {
                    self.voice_announce(a);
                }
                self.watching_of_roster(r.watching);
            }),
            ServerMsgType::VoiceWatching => decode(env).map(|w: VoiceWatching| {
                self.domain.apply_voice_watching(w);
                self.signal_watching();
            }),
            ServerMsgType::VoiceMoved => decode(env).map(|m: VoiceMoved| {
                self.voice(VoiceSignal::Moved {
                    to: m.to_channel_id,
                    by: m.by_user_id,
                    afk: m.reason.as_deref() == Some("afk"),
                });
            }),
            ServerMsgType::VoiceSpeaking => decode(env).map(|s: VoiceSpeaking| {
                self.voice(VoiceSignal::Speaking {
                    user: s.user_id,
                    speaking: s.speaking,
                });
            }),
            ServerMsgType::VoiceConfig => decode(env).map(|c: VoiceConfig| {
                self.voice(VoiceSignal::Config {
                    channel: c.channel_id,
                    bitrate: c.bitrate,
                    quality: c.quality,
                });
            }),
            ServerMsgType::VoiceDisconnected => decode(env).map(|d: VoiceDisconnected| {
                self.voice(VoiceSignal::Disconnected {
                    channel: d.channel_id,
                    end: d.end(),
                });
            }),
            ServerMsgType::MemberJoin => decode(env).map(|j: MemberJoin| {
                let fills = self.domain.voice_identity_fills();
                let d = self.domain.members_mut().apply_join(&j);
                self.emit(d);
                self.resignal_refilled(&fills);
            }),
            ServerMsgType::MemberUpdate => decode(env).map(|u: MemberUpdate| {
                let d = self
                    .domain
                    .members_mut()
                    .apply_role_updates(std::slice::from_ref(&u));
                self.emit(d);
            }),
            ServerMsgType::MemberUpdateBatch => decode(env).map(|b: MemberUpdateBatch| {
                let d = self.domain.members_mut().apply_role_updates(&b.members);
                self.emit(d);
            }),
            ServerMsgType::UserUpdate => decode(env).map(|u: UserUpdate| {
                let fills = self.domain.voice_identity_fills();
                let d = self.domain.apply_user_update(&u);
                self.emit(d);
                self.resignal_refilled(&fills);
            }),
            ServerMsgType::MemberBan => decode(env).map(|b: MemberBan| {
                let d = self.domain.apply_ban(b.user_id);
                self.emit(d);
            }),
            ServerMsgType::Presence => decode(env).map(|p: Presence| {
                let d = self.domain.members_mut().apply_presence(&p);
                self.emit(d);
                self.hear_own_status(std::slice::from_ref(&p));
            }),
            ServerMsgType::PresenceBatch => decode(env).map(|b: PresenceBatch| {
                let d = self
                    .domain
                    .members_mut()
                    .apply_presence_batch(&b.updates, b.full);
                self.emit(d);
                self.hear_own_status(&b.updates);
            }),
            ServerMsgType::Pong => {
                for reply in self.pings.drain(..) {
                    let _ = reply.send(());
                }
                Ok(())
            }
            ServerMsgType::Typing => decode(env).map(|t: Typing| {
                let d = self
                    .domain
                    .apply_typing(t.channel_id, t.user_id, Instant::now());
                self.emit(d);
            }),
            ServerMsgType::RolesUpdate => decode(env).map(|r: RolesUpdate| {
                let d = self.domain.members_mut().set_roles(&r.roles);
                self.emit(d);
            }),
            ServerMsgType::MemberTimeouts => decode(env).map(|t: MemberTimeouts| {
                let d = self.domain.members_mut().set_timeouts(&t.timeouts);
                self.emit(d);
            }),
            k if call_frames::handles(k) => self.dispatch_call_frame(k, env),
            k if server_frames::handles(k) => {
                let done = self.dispatch_server_frame(k, env);
                self.follow_game_policy(live);
                done
            }
            ServerMsgType::ServerRestart => decode(env).map(|r: ServerRestart| {
                let plan = (r.delay_seconds > 0).then(|| {
                    let spread = Duration::from_millis(u64::from(r.reconnect_spread_ms));
                    RestartPlan {
                        drop_at: Instant::now() + Duration::from_secs(u64::from(r.delay_seconds)),
                        offset: jitter(&mut self.rng, Duration::ZERO, spread),
                        // The frame has no time of its own: right after a
                        // resume it may be about a restart long done.
                        shown: !self.replay.resuming(self.clock.now_ms()),
                    }
                });
                self.set_restart(plan, live);
            }),
            ServerMsgType::Error => match decode::<ErrorFrame>(env) {
                Ok(e) => return self.on_error(&e, env.id),
                Err(e) => Err(e),
            },
            // Known types without a reducer are counted and ignored
            // (section 5.5).
            _ => Ok(()),
        };
        if decoded.is_err() {
            // A known frame that fails typed decode: its seq is consumed by
            // the caller, full state is owed, and a gap resume is armed.
            bump(&self.counters.decode_failures);
            if kind == ServerMsgType::Ready {
                // Sent once and without a `seq`: nothing would bring it
                // again on this socket.
                self.full_state_owed = true;
                return Some(AttemptEnd::Unreadable);
            }
            if env.seq.is_some() {
                self.full_state_owed = true;
                self.arm_gap(ctx);
            }
        }
        None
    }

    pub(super) fn on_error(
        &mut self,
        e: &ErrorFrame,
        request: Option<RequestId>,
    ) -> Option<AttemptEnd> {
        let code = e.code();
        // Whatever the screen then says, a report can be looked up by it.
        tracing::info!(?code, "the server sent an error");
        match code {
            Some(WsErrorCode::SessionReplaced) => {
                return Some(AttemptEnd::Terminal(TerminalReason::SessionReplaced));
            }
            Some(WsErrorCode::Banned) => return Some(AttemptEnd::Terminal(TerminalReason::Banned)),
            _ => {}
        }
        if let Some(req) = request {
            if self.presence.refused(req, code, Instant::now()) {
                self.show_own_status();
                return None;
            }
            if self.game.refused(req, code) {
                return None;
            }
            if self.thread_focus_sent == Some(req) {
                // Threads opened faster than the server allows: without the
                // focus the newest one gets no messages, so it asks again.
                if code == Some(WsErrorCode::RateLimited) {
                    let wait = Duration::from_millis(e.retry_after_ms.unwrap_or(1_000));
                    self.thread_focus_at = Some(Instant::now() + wait.min(MAX_THREAD_FOCUS_WAIT));
                }
                return None;
            }
            if let Some((id, channel)) = self.domain.refuse_send(req, code) {
                if code == Some(WsErrorCode::AttachmentsUnavailable)
                    && self.file_sends.contains_key(&id)
                {
                    // Nothing but files, and none of them could be attached:
                    // they go back to the draft instead of a dead row.
                    let skipped = self.domain.outbox().file_ids(id);
                    self.discard(id, Delivery::Answered { skipped });
                    return None;
                }
                let mut d = self.domain.echo_changed(id, channel);
                if code == Some(WsErrorCode::SlowMode) {
                    // The server decides when the next one is allowed.
                    d.extend(self.domain.start_slow_mode(channel, Instant::now()));
                }
                self.emit(d);
                return None;
            }
            let retry_after = e.retry_after_ms.map(Duration::from_millis);
            if self.posts.refused(req, code, retry_after) {
                return None;
            }
            if let Some(waits) = self.actions.refused(req, code) {
                if waits == crate::actions::Waits::ThreadCreate
                    && code == Some(WsErrorCode::ThreadExists)
                    && let Some(t) = e.thread_id
                {
                    self.read_thread(t, None);
                }
                if let crate::actions::Waits::Ring(channel) = waits {
                    self.ring_refused(channel, code);
                }
                self.undo_refused(waits);
                return None;
            }
            if self.last_join.take_if(|r| *r == req).is_some() {
                self.outstanding_join = None;
                self.voice(VoiceSignal::JoinFailed {
                    request: req,
                    code,
                    sent: true,
                });
            }
            if let Some(at) = self.video_frames.iter().position(|(_, r, _)| *r == req) {
                let (video, request, _) = self.video_frames.remove(at);
                self.voice(VoiceSignal::VideoRefused {
                    video,
                    request,
                    code,
                });
            }
            return None;
        }
        // Older servers send refusals without an id.
        if code == Some(WsErrorCode::VideoLimit)
            // Only one that turns a video on is refused for this.
            && let Some(at) = self.video_frames.iter().rposition(|(_, _, on)| *on)
        {
            let (video, request, _) = self.video_frames.remove(at);
            self.voice(VoiceSignal::VideoRefused {
                video,
                request,
                code,
            });
        }
        if let (Some((req, _)), Some(c)) = (self.outstanding_join, code)
            && JOIN_REFUSAL_CODES.contains(&c)
        {
            self.outstanding_join = None;
            self.voice(VoiceSignal::JoinFailed {
                request: req,
                code: Some(c),
                sent: true,
            });
        } else if code == Some(WsErrorCode::Forbidden) {
            self.voice(VoiceSignal::Forbidden);
        }
        None
    }

    // ----- commands --------------------------------------------------------

    pub(super) fn flush_presence(&mut self, live: &Live) {
        let (now, now_ms) = (Instant::now(), self.wall_ms());
        self.presence.end_timer(now_ms);
        let due = self.presence.take_due(now, now_ms);
        self.show_own_status();
        let Some((waiting, frame)) = due else {
            return;
        };
        let id = new_request_id();
        if write(live, Some(id), &frame) {
            self.presence.sent(id, waiting, frame.status, now);
        } else {
            self.presence.unsent(waiting, now);
        }
    }

    /// Tells the server which game runs, when it does not know yet.
    pub(super) fn flush_game(&mut self, live: &Live) {
        while let Some(frame) = self.game.due() {
            let id = new_request_id();
            if !write(live, Some(id), &frame) {
                return;
            }
            self.game.sent(id, &frame);
        }
    }

    /// The server may have said whether it shows games.
    pub(super) fn follow_game_policy(&mut self, live: &Live) {
        let on = self.domain.server().policies().shows_games();
        if self.game.server_shows(on) {
            self.flush_game(live);
        }
    }

    /// The viewer's own entries of a presence frame, for the status rules.
    pub(super) fn hear_own_status(&mut self, updates: &[Presence]) {
        let Some(me) = self.domain.me().map(|m| m.id) else {
            return;
        };
        for p in updates.iter().filter(|p| p.user_id == me) {
            self.presence.heard(p.status, Instant::now());
        }
        self.show_own_status();
    }

    /// This device's clock, Unix ms.
    pub(super) fn wall_ms(&self) -> i64 {
        i64::try_from(self.clock.now_ms()).unwrap_or(i64::MAX)
    }

    /// Puts the status this device shows for the viewer in their member
    /// row, where every view reads it.
    pub(super) fn show_own_status(&mut self) {
        let row = self.domain.me().map(|m| m.id).and_then(|me| {
            let row = self.domain.members().presence(me)?;
            Some((me, crate::rows::PresenceRow::clone(row)))
        });
        if let Some((me, mut row)) = row
            && let Some(own) = self.presence.own()
        {
            let before = row.clone();
            row.status = own;
            row.until_ms = self.presence.timer().map(|t| t.until_ms);
            row.custom_until_ms = self.presence.clears_at(row.custom_status.as_deref());
            if row == before {
                return self.calls_changed(Vec::new(), Vec::new());
            }
            let d = self.domain.members_mut().set_presence(me, row);
            self.emit(d);
        }
        self.calls_changed(Vec::new(), Vec::new());
    }

    pub(super) fn set_connected(&mut self, live: &Live) {
        let restart_at = self.restart.as_ref().filter(|r| r.shown);
        self.set_state(ConnectionState::Connected {
            attempt: live.id,
            restart_at: restart_at.map(|r| r.drop_at.into_std()),
        });
    }

    /// An announced restart, or its end. The connection stays up until the
    /// server drops it.
    pub(super) fn set_restart(&mut self, plan: Option<RestartPlan>, live: &Live) {
        self.restart = plan;
        if !self.unreadable {
            self.set_connected(live);
        }
    }
}
