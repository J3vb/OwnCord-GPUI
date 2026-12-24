//! What each command does.

use crate::outbox::Delivery;
use crate::session::{
    Live, MAX_PINGS, OwnVideo, SelfState, SessionCommand, Task, VoiceFrame, bump, new_request_id,
    random_bytes, write,
};
use crate::state::{JumpStart, PageDir};
use owncord_proto::payloads::{Ping, TypingStart, VoiceCamera, VoiceJoin, VoiceScreenshare};
use std::sync::Arc;
use tokio::time::Instant;

impl Task {
    pub(in crate::session) fn handle_command(&mut self, cmd: SessionCommand, live: Option<&Live>) {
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
                // One the user did not ask for depends on where the server
                // has them, which `ready` tells first.
                let live = live.filter(|_| user_initiated || !self.marks_held);
                if live.is_some_and(|l| write(l, Some(request), &join)) {
                    self.outstanding_join = Some((request, channel));
                    self.last_join = Some(request);
                } else {
                    self.join_not_sent(request);
                }
            }
            SessionCommand::VoiceLeave { reply } => self.leave_call(live, reply),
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
                    VoiceFrame::Mute(m) => {
                        write(l, Some(self.self_state_request(SelfState::Muted)), m)
                    }
                    VoiceFrame::Deafen(d) => {
                        write(l, Some(self.self_state_request(SelfState::Deafened)), d)
                    }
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
}
