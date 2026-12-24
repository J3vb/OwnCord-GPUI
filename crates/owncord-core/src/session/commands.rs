//! What a command does, and the outbox it feeds.

use std::sync::Arc;
use std::time::Duration;

use owncord_proto::payloads::{Ping, TypingStart, VoiceCamera, VoiceJoin, VoiceScreenshare};
use owncord_proto::{ChannelId, ClientMessageId, RequestId};
use tokio::time::Instant;

use super::{
    CLOCK_SLACK_MS, Live, MAX_PINGS, OwnVideo, SessionCommand, Task, VoiceFrame, VoiceSignal, bump,
    new_request_id, random_bytes, write,
};
use crate::delta::{DeltaKind, WindowKey};
use crate::outbox::{Delivery, MAX_RETRY_WINDOW, Reminted};
use crate::rows::MessageKey;
use crate::state::{JumpStart, PageDir};

impl Task {
    pub(super) fn handle_command(&mut self, cmd: SessionCommand, live: Option<&Live>) {
        match cmd {
            SessionCommand::OpenDm { user, reply } => self.start_open_dm(user, reply),
            SessionCommand::GroupDm { op, reply } => self.start_group_dm(op, reply),
            SessionCommand::DmRequest {
                id,
                decision,
                reply,
            } => self.start_decide_request(id, decision, reply),
            SessionCommand::CloseDm { channel, reply } => {
                let dms = Arc::clone(&self.dms);
                self.aux.spawn(async move {
                    let _ = reply.send(dms.close(channel).await);
                });
            }
            SessionCommand::UpdateProfile { changes, reply } => {
                let username = self
                    .domain
                    .me()
                    .and_then(|me| self.domain.members().get(me.id))
                    .map(|row| row.username.to_string());
                let Some(username) = username else {
                    let _ = reply.send(Err(crate::error::ApiError::Unavailable));
                    return;
                };
                let source = Arc::clone(&self.profile_source);
                self.aux.spawn(async move {
                    let edit = crate::profile_api::ProfileEdit { username, changes };
                    let _ = reply.send(source.update_profile(edit).await);
                });
            }
            SessionCommand::Note { user, text, reply } => {
                let source = Arc::clone(&self.profile_source);
                self.aux.spawn(async move {
                    let _ = reply.send(match text {
                        Some(text) => source.set_note(user, text).await,
                        None => source.note(user).await,
                    });
                });
            }
            SessionCommand::Privacy { call, reply } => self.start_privacy(call, reply),
            SessionCommand::AgeConsent {
                channel,
                agreed,
                reply,
            } => self.start_age_consent(channel, agreed, reply),
            SessionCommand::ManageChannels { op, reply } => {
                let source = Arc::clone(&self.channels_source);
                self.aux.spawn(async move {
                    let _ = reply.send(source.manage(op).await);
                });
            }
            SessionCommand::SetPresence(update) => {
                self.presence.set(update);
                self.show_own_status();
                if let Some(l) = live {
                    self.flush_presence(l);
                }
            }
            SessionCommand::Away(away) => {
                self.user_away = away;
                if self.presence.away(away) {
                    self.show_own_status();
                    if let Some(l) = live {
                        self.flush_presence(l);
                    }
                }
            }
            SessionCommand::Playing(game) => {
                self.game.want(game);
                if let Some(l) = live {
                    self.flush_game(l);
                }
            }
            SessionCommand::Send {
                request,
                channel,
                content,
                replying,
                files,
                reply,
            } => {
                let floor = self.domain.capabilities().message_retry_floor_ms;
                let millis = self.server_now_ms().max(floor);
                let random = random_bytes();
                if self.domain.outbox().is_full(&content) {
                    self.discard_unreachable_sends();
                }
                let outbox = self.domain.outbox_mut();
                let result = match &files {
                    None => outbox.enqueue_reply(channel, &content, replying, millis, random),
                    Some(f) => outbox.enqueue_held(
                        channel,
                        &content,
                        replying,
                        Arc::clone(&f.shown),
                        millis,
                        random,
                    ),
                };
                if let Ok(id) = result {
                    if let Some(f) = files {
                        self.file_sends.insert(id, f.settled);
                    }
                    self.queued(id, channel, request, live);
                }
                let _ = reply.send(result);
            }
            SessionCommand::SendSticker {
                request,
                channel,
                sticker,
                replying,
                reply,
            } => {
                let floor = self.domain.capabilities().message_retry_floor_ms;
                let millis = self.server_now_ms().max(floor);
                if self.domain.outbox().is_full(&sticker.name) {
                    self.discard_unreachable_sends();
                }
                let result = self.domain.outbox_mut().enqueue_sticker(
                    channel,
                    sticker,
                    replying,
                    millis,
                    random_bytes(),
                );
                if let Ok(id) = result {
                    self.queued(id, channel, request, live);
                }
                let _ = reply.send(result);
            }
            SessionCommand::FilesReady {
                id,
                files,
                until_ms,
            } => {
                let until = self.to_server_ms(until_ms);
                if self.domain.outbox_mut().release(id, files, until) {
                    self.emit_echo(id);
                    if let Some(l) = live {
                        self.domain.outbox_mut().owe(id, None);
                        self.flush_outbox(l);
                    }
                }
            }
            SessionCommand::FilesHeld { id, failed } => {
                if self.domain.outbox_mut().set_held(id, failed) {
                    self.emit_echo(id);
                }
            }
            SessionCommand::Retry { id, reply } => {
                let result = self.domain.outbox_mut().retry(id);
                if result.is_ok() {
                    self.emit_echo(id);
                    if let Some(l) = live {
                        self.domain.outbox_mut().owe(id, None);
                        self.flush_outbox(l);
                    }
                }
                let _ = reply.send(result);
            }
            SessionCommand::Discard { id } => self.discard(id, Delivery::Discarded),
            SessionCommand::MarkRead { channels } => {
                let read = channels
                    .into_iter()
                    .filter_map(|c| self.domain.mark_read(c))
                    .collect();
                self.emit(read);
                if let Some(l) = live {
                    self.send_marks(l);
                }
            }
            SessionCommand::Typing { channel } => {
                let now = Instant::now();
                let refused = self
                    .domain
                    .channel_row(channel)
                    .is_some_and(|c| c.can_send == Some(false));
                if let Some(l) = live
                    && !refused
                    && self.typing_out.due(channel, now)
                    && write(
                        l,
                        None,
                        &TypingStart {
                            channel_id: channel,
                        },
                    )
                {
                    self.typing_out.sent(channel, now);
                }
            }
            SessionCommand::ReadRequests => self.start_request_read(),
            SessionCommand::VoiceJoin {
                request,
                channel,
                user_initiated,
                password,
            } => {
                let join = VoiceJoin {
                    channel_id: channel,
                    user_initiated,
                    password,
                };
                if live.is_some_and(|l| write(l, Some(request), &join)) {
                    self.outstanding_join = Some((request, channel));
                    self.last_join = Some(request);
                } else {
                    self.voice(VoiceSignal::JoinFailed {
                        request,
                        code: None,
                    });
                }
            }
            SessionCommand::VoiceLeave { reply } => self.queue_leave(live, Some(reply)),
            SessionCommand::VoiceResync => self.owe_voice_resync(),
            SessionCommand::Ping { reply } => {
                if let Some(live) = live
                    && self.pings.len() < MAX_PINGS
                    && write(live, None, &Ping {})
                {
                    self.pings.push(reply);
                }
            }
            // Offline, pages wait: the reconnect revalidates every window.
            SessionCommand::LoadOlder { window } if live.is_some() => {
                if self.domain.first_read_failed(window) {
                    self.start_fetch(window);
                } else {
                    self.start_page(window, PageDir::Older);
                }
            }
            SessionCommand::LoadNewer { window } if live.is_some() => {
                self.start_page(window, PageDir::Newer);
            }
            SessionCommand::LoadOlder { .. } | SessionCommand::LoadNewer { .. } => {}
            SessionCommand::ReleaseHistory { window } => {
                let d = self.domain.release_history(window);
                self.emit(d);
            }
            SessionCommand::Seen { channel, message } => {
                let d = self.domain.seen(channel, message);
                self.emit(d.into_iter().collect());
                if let Some(l) = live {
                    self.send_marks(l);
                }
            }
            SessionCommand::JumpToPresent { window } => {
                let jumping = self
                    .domain
                    .clear_anchor(window)
                    .map(|d| self.emit(d))
                    .is_some();
                self.show_present(window, jumping, live);
            }
            SessionCommand::JumpToMessage { window, message } => {
                match self.domain.jump_to(window, message) {
                    JumpStart::Answered(d) => self.emit(d),
                    JumpStart::Fetch(d) => {
                        self.emit(d);
                        if live.is_some() {
                            self.start_fetch(window);
                        }
                    }
                    JumpStart::Pending => {}
                }
            }
            SessionCommand::VoiceFrame(frame) => {
                let sent = live.is_some_and(|l| match &frame {
                    // An id, so an error answering the frame is never
                    // read as an id-less join refusal.
                    VoiceFrame::Announce(a) => write(l, Some(new_request_id()), a),
                    VoiceFrame::Offer(o) => write(l, Some(new_request_id()), o),
                    VoiceFrame::Speak(s) => write(l, Some(new_request_id()), s),
                    VoiceFrame::Watch(w) => write(l, Some(new_request_id()), w),
                    VoiceFrame::Mute(m) => write(l, Some(new_request_id()), m),
                    VoiceFrame::Deafen(d) => write(l, Some(new_request_id()), d),
                    VoiceFrame::Video {
                        video,
                        request,
                        enabled,
                    } => {
                        self.video_frames.retain(|(of, _, _)| of != video);
                        self.video_frames.push((*video, *request, *enabled));
                        let (request, enabled) = (Some(*request), *enabled);
                        match video {
                            OwnVideo::Camera => write(l, request, &VoiceCamera { enabled }),
                            OwnVideo::Screen => write(l, request, &VoiceScreenshare { enabled }),
                        }
                    }
                    VoiceFrame::RefreshToken(r) => write(l, Some(new_request_id()), r),
                });
                if !sent {
                    bump(&self.counters.voice_frames_unsent);
                }
            }
            SessionCommand::Act {
                request,
                channel,
                message,
                action,
                reply,
            } => self.act(live, request, channel, message, action, reply),
            SessionCommand::LoadPins { channel, reply } => self.load_pins(channel, reply),
            SessionCommand::LoadMessage {
                channel,
                message,
                reply,
            } => self.load_message(channel, message, reply),
            SessionCommand::LoadReactionUsers {
                channel,
                message,
                emoji,
                reply,
            } => self.load_reaction_users(channel, message, &emoji, reply),
            SessionCommand::CallAct {
                request,
                action,
                reply,
            } => self.call_act(live, request, action, reply),
            SessionCommand::AloneIn { channel, reply } => {
                let _ = reply.send(self.alone_in(channel));
            }
            SessionCommand::PollAct {
                request,
                action,
                reply,
            } => self.poll_act(live, request, action, reply),
            SessionCommand::Forward {
                request,
                action,
                reply,
            } => self.forward_act(live, request, action, reply),
            SessionCommand::NewMessageId { reply } => {
                let _ = reply.send(self.new_message_id());
            }
            SessionCommand::ThreadAct {
                request,
                action,
                reply,
            } => self.thread_act(live, request, action, reply),
            SessionCommand::CreatePost {
                request,
                post,
                reply,
            } => self.create_post(live, request, post, reply),
            SessionCommand::SetSidebarPin {
                request,
                channel,
                pinned,
                reply,
            } => self.set_sidebar_pin(live, request, channel, pinned, reply),
            SessionCommand::LoadThread { thread, reply } => self.read_thread(thread, Some(reply)),
            SessionCommand::LoadThreads {
                channel,
                query,
                reply,
            } => self.load_threads(channel, query, reply),
            SessionCommand::MarkServerRead => {
                let d = self.domain.mark_channels_read();
                self.emit(d);
                if let Some(l) = live {
                    self.send_marks(l);
                }
            }
            SessionCommand::NetworkUp | SessionCommand::ResumeAfterCert => {}
            SessionCommand::Close { reply } => {
                self.close_reply = Some(reply);
                self.stop.cancel();
            }
        }
    }

    /// Whether the first `ready` is still due: a message minted from a wrong
    /// PC clock gets its id again once it arrives, so none is written before.
    pub(super) fn outbox_waits_for_clock(&self) -> bool {
        self.marks_held && !self.clock_known
    }

    /// The first `ready`: with a PC clock far off the server's, messages not
    /// written yet get ids the server takes.
    pub(super) fn remint_outbox(&mut self) {
        if self.domain.clock_offset_ms().unsigned_abs() <= CLOCK_SLACK_MS {
            return;
        }
        let floor = self.domain.capabilities().message_retry_floor_ms;
        let millis = self.server_now_ms().max(floor);
        let new = self.domain.outbox_mut().remint(millis, random_bytes);
        self.show_reminted(new);
    }

    /// The rows of messages that got another id.
    pub(super) fn show_reminted(&mut self, reminted: Vec<Reminted>) {
        for (old, new, channel) in reminted {
            self.emit(vec![DeltaKind::MessageRemoved {
                window: WindowKey(channel),
                key: MessageKey::Local(old),
            }]);
            let d = self.domain.echo_appended(new, channel);
            self.emit(d);
        }
    }

    /// Reads the newest page of a window deep in history; offline the
    /// reconnect does.
    fn show_present(&mut self, w: WindowKey, jumping: bool, live: Option<&Live>) {
        if live.is_none() {
            self.domain.owe_present(w);
        } else if jumping || self.domain.is_detached(w) {
            self.start_fetch(w);
        }
    }

    /// The outbox took the message `id`: its row shows and, while connected,
    /// it goes out.
    fn queued(
        &mut self,
        id: ClientMessageId,
        channel: ChannelId,
        request: RequestId,
        live: Option<&Live>,
    ) {
        let d = self.domain.echo_appended(id, channel);
        self.emit(d);
        // Sending from deep in history shows the present.
        let w = WindowKey(channel);
        let jumping = self.domain.clear_anchor(w).map(|d| self.emit(d)).is_some();
        self.show_present(w, jumping, live);
        if let Some(l) = live {
            self.domain.outbox_mut().owe(id, Some(request));
            self.flush_outbox(l);
        }
    }

    /// Writes every outbox entry whose turn it is.
    pub(super) fn flush_outbox(&mut self, live: &Live) {
        if self.outbox_waits_for_clock() {
            return;
        }
        let now = Instant::now();
        while let Some((_, id)) = self.domain.outbox_due(now).filter(|(at, _)| *at <= now) {
            let request = self
                .domain
                .outbox_mut()
                .take_request(id)
                .unwrap_or_else(new_request_id);
            let Some(frame) = self.domain.outbox_mut().frame_for(id, request, now) else {
                return;
            };
            // A full writer queue leaves the entry for the next auth_ok.
            if write(live, Some(request), &frame) {
                self.domain.outbox_mut().note_sent(id);
            }
        }
    }

    /// `ms` of this device's clock on the server's clock.
    pub(super) fn to_server_ms(&self, ms: u64) -> u64 {
        let ms = i64::try_from(ms).unwrap_or(i64::MAX);
        u64::try_from(ms.saturating_add(self.domain.clock_offset_ms())).unwrap_or(0)
    }

    pub(super) fn server_now_ms(&self) -> u64 {
        self.to_server_ms(self.clock.now_ms())
    }

    /// Takes an entry out of the outbox and its echo off the screen; its
    /// files learn `why`.
    pub(super) fn discard(&mut self, id: ClientMessageId, why: Delivery) {
        let channel = self.domain.outbox_channel(id);
        if self.domain.outbox_mut().discard(id)
            && let Some(c) = channel
        {
            self.emit(vec![DeltaKind::MessageRemoved {
                window: WindowKey(c),
                key: MessageKey::Local(id),
            }]);
        }
        if let Some(settled) = self.file_sends.remove(&id) {
            let _ = settled.try_send(why);
        }
    }

    /// Makes room in a full outbox: drops the failed messages of channels
    /// the session does not have, which no view can show or discard. Until
    /// then they are kept, since a channel the user lost sight of can come
    /// back.
    pub(super) fn discard_unreachable_sends(&mut self) {
        if !self.clock_known {
            return;
        }
        let ids = self
            .domain
            .outbox()
            .ids_where(|c, failed| failed && !self.domain.has_conversation(c));
        for id in ids {
            self.discard(id, Delivery::Discarded);
        }
    }

    /// Tells every message with files that just left the outbox which of
    /// them were `skipped`. Called after each frame that acknowledges.
    pub(super) fn settle_file_sends(&mut self, skipped: &[String]) {
        let outbox = self.domain.outbox();
        let done: Vec<ClientMessageId> = self
            .file_sends
            .keys()
            .copied()
            .filter(|id| !outbox.contains(*id))
            .collect();
        for id in done {
            if let Some(settled) = self.file_sends.remove(&id) {
                let _ = settled.try_send(Delivery::Answered {
                    skipped: skipped.to_vec(),
                });
            }
        }
    }

    /// An outbox entry's shown state changed.
    pub(super) fn emit_echo(&mut self, id: ClientMessageId) {
        if let Some(channel) = self.domain.outbox_channel(id) {
            let d = self.domain.echo_changed(id, channel);
            self.emit(d);
        }
    }

    pub(super) fn outbox_tick(&mut self) {
        let now = Instant::now();
        let now_ms = self.server_now_ms();
        let window = self
            .domain
            .capabilities()
            .message_retry_window_seconds
            .map_or(MAX_RETRY_WINDOW, Duration::from_secs);
        let changed = self.domain.outbox_mut().expire(now, now_ms, window);
        for id in changed {
            self.emit_echo(id);
        }
        self.hold_lapsed(now_ms);
    }

    /// Holds the entries whose uploads may be gone, and asks for new ones.
    pub(super) fn hold_lapsed(&mut self, now_ms: u64) {
        for id in self.domain.outbox_mut().hold_lapsed(now_ms) {
            self.emit_echo(id);
            if let Some(settled) = self.file_sends.get(&id) {
                let _ = settled.try_send(Delivery::Lapsed);
            }
        }
    }
}
