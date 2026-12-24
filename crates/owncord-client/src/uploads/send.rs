//! A message sent while its files upload. One task per message follows it
//! from [`Uploads::send`] until the server stored it or the user discarded
//! it, and is the only one that tells the session about it, so the message
//! is released at most once. Ported from the current client (J3vb/OwnCord,
//! `Client/src/features/messaging/sendQueue.ts`).

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use owncord_core::{
    Busy, ConnectionState, Delivery, FailReason, OutboxError, ReplyTo, SendTicket, SessionCommand,
};
use owncord_proto::payloads::{Attachment, UploadPolicy, message_too_long};
use owncord_proto::{ChannelId, ClientMessageId, SessionId};
use tokio::sync::{mpsc, oneshot, watch};

use super::{
    Inner, Item, Live, MAX_ATTACHMENTS, SendRefusal, Status, UploadFailure, UploadFile, UploadId,
    Uploads,
};

/// The id of the row a message got, or why the outbox refused it.
type Answer = oneshot::Receiver<Result<ClientMessageId, OutboxError>>;

/// The next try after the session's command queue was full.
const BUSY_WAIT: Duration = Duration::from_millis(250);

/// A message with files on its way.
pub(super) struct Send {
    /// Its row's id, once the outbox gave it one.
    message: Option<ClientMessageId>,
    phase: Phase,
    /// The phase the session's row shows.
    told: Phase,
    /// The session found its uploads too old: they go up again.
    lapsed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    /// Its files upload.
    Uploading,
    /// Stopped until the user retries.
    Stopped(FailReason),
    /// Handed to the outbox: from here on the outbox sends it.
    Released,
}

/// The send behind `message`, while its files are what it waits for.
pub(super) fn find(live: &Live, message: ClientMessageId) -> Option<u64> {
    live.sends
        .iter()
        .find(|(_, s)| s.message == Some(message) && s.phase != Phase::Released)
        .map(|(id, _)| *id)
}

/// Whether `send` is with the outbox.
pub(super) fn released(sends: &BTreeMap<u64, Send>, send: u64) -> bool {
    sends.get(&send).is_some_and(|s| s.phase == Phase::Released)
}

impl Inner {
    /// Stops the uploads of `send` that still run; those that landed stay
    /// for a retry.
    fn stop_send(&self, live: &mut Live, send: u64, why: FailReason) {
        if let Some(s) = live.sends.get_mut(&send) {
            s.phase = Phase::Stopped(why);
        }
        for item in live.items.values_mut().filter(|i| i.send == Some(send)) {
            if matches!(item.status, Status::Waiting | Status::Uploading) {
                item.cancel.cancel();
                item.run += 1;
                item.status = Status::Failed(UploadFailure::Cancelled);
            }
        }
    }

    /// Uploads again every file of `send` whose upload the server may not
    /// have (any more). Whether there was one.
    fn refresh_send(self: &Arc<Self>, session: SessionId, live: &mut Live, send: u64) -> bool {
        let now = live.clock.now_ms();
        self.upload_again(session, live, send, |i| !i.fresh(now))
    }

    /// Uploads again the files of `send` that `which` picks and that are not
    /// on their way already. Whether there was one.
    fn upload_again(
        self: &Arc<Self>,
        session: SessionId,
        live: &mut Live,
        send: u64,
        which: impl Fn(&Item) -> bool,
    ) -> bool {
        let picked: Vec<(UploadId, Option<String>)> = live
            .of_send(send)
            .filter(|(_, i)| !matches!(i.status, Status::Waiting | Status::Uploading))
            .filter(|(_, i)| which(i))
            .map(|(id, i)| match &i.status {
                Status::Done { reply, .. } => (id, Some(reply.id.clone())),
                _ => (id, None),
            })
            .collect();
        for (id, old) in &picked {
            self.start(session, live, *id, old.clone());
        }
        !picked.is_empty()
    }

    /// Does what `send` is ready for. `true` asks for another call soon.
    fn step(self: &Arc<Self>, session: SessionId, send: u64, connected: bool) -> bool {
        let mut sessions = self.lock();
        let Some(live) = sessions.get_mut(&session) else {
            return false;
        };
        let mut changed = false;
        let sent = self.advance(session, live, send, connected, &mut changed);
        drop(sessions);
        if changed {
            self.tick();
        }
        sent.is_err()
    }

    /// The part of [`Inner::step`] under the lock.
    fn advance(
        self: &Arc<Self>,
        session: SessionId,
        live: &mut Live,
        send: u64,
        connected: bool,
        changed: &mut bool,
    ) -> Result<(), Busy> {
        let failed = live
            .of_send(send)
            .any(|(_, i)| matches!(i.status, Status::Failed(_)));
        let Some((message, phase)) = live
            .sends
            .get(&send)
            .and_then(|s| s.message.zip(Some(s.phase)))
        else {
            return Ok(());
        };
        if phase == Phase::Uploading && failed {
            self.stop_send(live, send, FailReason::UploadFailed);
            *changed = true;
        }
        let Some(s) = live.sends.get_mut(&send) else {
            return Ok(());
        };
        if s.told != s.phase {
            let failed = match s.phase {
                Phase::Stopped(why) => Some(why),
                Phase::Uploading => None,
                Phase::Released => return Ok(()),
            };
            live.session.command(SessionCommand::FilesHeld {
                id: message,
                failed,
            })?;
            s.told = s.phase;
        }
        if s.phase != Phase::Uploading || !connected {
            return Ok(());
        }
        if std::mem::take(&mut s.lapsed) {
            self.upload_again(session, live, send, |_| true);
            *changed = true;
        }
        let missing = live
            .of_send(send)
            .any(|(_, i)| !matches!(i.status, Status::Done { .. }));
        if missing {
            return Ok(());
        }
        if self.refresh_send(session, live, send) {
            *changed = true;
            return Ok(());
        }
        let (mut files, mut until_ms) = (Vec::new(), u64::MAX);
        for (_, item) in live.of_send(send) {
            if let Status::Done { reply, at_ms } = &item.status {
                files.push(Attachment::from(reply.clone()));
                until_ms = until_ms.min(at_ms.saturating_add(item.trusted_ms));
            }
        }
        live.session.command(SessionCommand::FilesReady {
            id: message,
            files: files.into(),
            until_ms,
        })?;
        if let Some(s) = live.sends.get_mut(&send) {
            s.phase = Phase::Released;
            s.told = Phase::Released;
        }
        *changed = true;
        Ok(())
    }

    /// The session holds `send` again: its uploads grew old before it was
    /// sent. They go up again once connected.
    fn hold_again(&self, session: SessionId, send: u64) {
        let mut sessions = self.lock();
        let s = sessions
            .get_mut(&session)
            .and_then(|l| l.sends.get_mut(&send));
        if let Some(s) = s {
            s.phase = Phase::Uploading;
            s.told = Phase::Uploading;
            s.lapsed = true;
        }
        drop(sessions);
        self.tick();
    }

    /// The message is off the outbox: its files go with it, back to the
    /// draft, or off the server.
    fn finish(&self, session: SessionId, send: u64, end: End) {
        let mut sessions = self.lock();
        let Some(live) = sessions.get_mut(&session) else {
            return;
        };
        live.sends.remove(&send);
        let ids: Vec<UploadId> = live.of_send(send).map(|(id, _)| id).collect();
        for id in ids {
            let skipped = match (&end, live.items.get(&id).map(|i| &i.status)) {
                (End::Refused, _) => true,
                (
                    End::Settled(Delivery::Answered { skipped }),
                    Some(Status::Done { reply, .. }),
                ) => skipped.contains(&reply.id),
                _ => false,
            };
            if skipped {
                if let Some(item) = live.items.get_mut(&id) {
                    item.send = None;
                    if !matches!(end, End::Refused) {
                        item.status = Status::Failed(UploadFailure::NotAttached);
                    }
                }
                continue;
            }
            if let Some(mut item) = live.items.remove(&id) {
                let ids = item.stop();
                if matches!(end, End::Settled(Delivery::Discarded)) {
                    self.withdraw(live, ids);
                }
            }
        }
        drop(sessions);
        self.tick();
    }
}

enum End {
    /// The outbox did not take the message.
    Refused,
    Settled(Delivery),
}

/// Follows one message (see the module docs).
async fn follow(
    inner: Arc<Inner>,
    session: SessionId,
    send: u64,
    ticket: SendTicket,
    mut delivery: mpsc::Receiver<Delivery>,
    mut state: watch::Receiver<ConnectionState>,
    answer: oneshot::Sender<Result<ClientMessageId, OutboxError>>,
) {
    // An error: the session ended, and `end_session` drops the rest.
    let Ok(taken) = ticket.result.await else {
        return;
    };
    if let Ok(message) = taken {
        if let Some(s) = inner
            .lock()
            .get_mut(&session)
            .and_then(|l| l.sends.get_mut(&send))
        {
            s.message = Some(message);
        }
        inner.tick();
    } else {
        inner.finish(session, send, End::Refused);
    }
    let _ = answer.send(taken);
    if taken.is_err() {
        return;
    }
    let mut changed = inner.changed.subscribe();
    let mut state_open = true;
    loop {
        changed.mark_unchanged();
        let connected = matches!(
            *state.borrow_and_update(),
            ConnectionState::Connected { .. }
        );
        let again = inner.step(session, send, connected);
        // Cancel safety: a queue, two watches and a sleep lose nothing.
        tokio::select! {
            end = delivery.recv() => match end {
                Some(Delivery::Lapsed) => inner.hold_again(session, send),
                Some(end) => return inner.finish(session, send, End::Settled(end)),
                None => return,
            },
            // `inner` holds the sender: this never fails.
            _ = changed.changed() => {}
            r = state.changed(), if state_open => state_open = r.is_ok(),
            () = tokio::time::sleep(BUSY_WAIT), if again => {}
        }
    }
}

impl Uploads {
    /// Sends the draft's files with `content`, which may be empty. The
    /// message shows as a pending row at once and goes out when its files
    /// are uploaded ([`Uploads::sending`] has their progress); a file whose
    /// upload the server may have forgotten goes up again first. The
    /// receiver answers with the row's id, or why the outbox refused the
    /// message; its files are back in the draft then.
    ///
    /// # Errors
    ///
    /// [`SendRefusal`]; the draft is unchanged then.
    pub fn send(
        &self,
        session: SessionId,
        channel: ChannelId,
        content: String,
        replying: Option<ReplyTo>,
    ) -> Result<oneshot::Receiver<Result<ClientMessageId, OutboxError>>, SendRefusal> {
        let mut sessions = self.inner.lock();
        let live = sessions.get_mut(&session).ok_or(SendRefusal::NoSession)?;
        let mut shown = Vec::new();
        for (_, item) in live.draft(channel) {
            if matches!(item.status, Status::Failed(_)) {
                return Err(SendRefusal::FailedFile);
            }
            shown.push(item.shown());
        }
        if shown.is_empty() {
            return Err(SendRefusal::NoFiles);
        }
        if shown.len() > MAX_ATTACHMENTS {
            return Err(SendRefusal::TooMany);
        }
        if message_too_long(&content) {
            return Err(SendRefusal::TooLong);
        }
        let (send, answered) = self.post(live, channel, content, replying, shown)?;
        for item in live.items.values_mut() {
            if item.channel == channel && item.send.is_none() {
                item.send = Some(send);
            }
        }
        drop(sessions);
        self.inner.tick();
        Ok(answered)
    }

    /// Sends `file` as a message of its own, with no text; the draft stays as
    /// it is. From there on as [`Uploads::send`]: when the outbox refuses the
    /// message, the file is in the draft.
    ///
    /// # Errors
    ///
    /// [`SendRefusal`]; nothing happened then.
    pub fn send_file(
        &self,
        session: SessionId,
        channel: ChannelId,
        file: UploadFile,
        policy: &UploadPolicy,
        replying: Option<ReplyTo>,
    ) -> Result<oneshot::Receiver<Result<ClientMessageId, OutboxError>>, SendRefusal> {
        if policy.max_upload_bytes == 0 || file.refused_by(policy).is_some() {
            return Err(SendRefusal::FailedFile);
        }
        let mut sessions = self.inner.lock();
        let live = sessions.get_mut(&session).ok_or(SendRefusal::NoSession)?;
        let mut item = Item::new(channel, file, policy, live.cancel.child_token());
        let shown = vec![item.shown()];
        let (send, answered) = self.post(live, channel, String::new(), replying, shown)?;
        item.send = Some(send);
        let id = UploadId(self.inner.next_id());
        live.items.insert(id, item);
        self.inner.start(session, live, id, None);
        drop(sessions);
        self.inner.tick();
        Ok(answered)
    }

    /// Shows a message that waits for the files `shown`, and follows it. The
    /// caller gives those files the send this returns, under the same lock.
    fn post(
        &self,
        live: &mut Live,
        channel: ChannelId,
        content: String,
        replying: Option<ReplyTo>,
        shown: Vec<Attachment>,
    ) -> Result<(u64, Answer), SendRefusal> {
        let (ticket, delivery) = live
            .session
            .send_with_files(channel, content, replying, shown.into())
            .map_err(|_| SendRefusal::Busy)?;
        let send = self.inner.next_id();
        live.sends.insert(
            send,
            Send {
                message: None,
                phase: Phase::Uploading,
                told: Phase::Uploading,
                lapsed: false,
            },
        );
        let (answer, answered) = oneshot::channel();
        let state = live.session.state();
        let ended = live.cancel.clone();
        let inner = Arc::clone(&self.inner);
        let session = live.session.id();
        // detached: ends with the message or the session; a panic drops `answer`, which
        // fails the message.
        self.inner.runtime.spawn(async move {
            // Cancel safety: the session is over, nothing of it is kept.
            tokio::select! {
                () = ended.cancelled() => {}
                () = follow(inner, session, send, ticket, delivery, state, answer) => {}
            }
        });
        Ok((send, answered))
    }

    /// Cancels the uploads of a message that waits for them: its row fails
    /// ([`FailReason::UploadCancelled`]) and nothing was sent. `false` when
    /// it is not waiting (any more). Discarding the row
    /// ([`SessionCommand::Discard`]) also takes its files off the server.
    pub fn cancel_send(&self, session: SessionId, message: ClientMessageId) -> bool {
        self.with_send(session, message, |inner, live, send| {
            let waits = live
                .sends
                .get(&send)
                .is_some_and(|s| s.phase == Phase::Uploading);
            if waits {
                inner.stop_send(live, send, FailReason::UploadCancelled);
            }
            waits
        })
    }

    /// Uploads what a failed or cancelled message still misses, and sends
    /// it then. `false` when it did not fail for its files: then
    /// [`Uploads::resend`] asks the outbox.
    pub fn retry_send(&self, session: SessionId, message: ClientMessageId) -> bool {
        self.with_send(session, message, |inner, live, send| {
            let Some(s) = live
                .sends
                .get_mut(&send)
                .filter(|s| matches!(s.phase, Phase::Stopped(_)))
            else {
                return false;
            };
            s.phase = Phase::Uploading;
            inner.refresh_send(session, live, send);
            true
        })
    }

    /// The user's Retry on a failed message with files, whatever it failed
    /// for; the outcome shows through its row. `false` when the session
    /// could not be asked.
    pub fn resend(&self, session: SessionId, message: ClientMessageId) -> bool {
        self.retry_send(session, message)
            || self.command(
                session,
                SessionCommand::Retry {
                    id: message,
                    reply: oneshot::channel().0,
                },
            )
    }

    /// Drops a failed message; what the server has of its files is
    /// withdrawn. `false` when the session could not be asked.
    pub fn discard_send(&self, session: SessionId, message: ClientMessageId) -> bool {
        self.command(session, SessionCommand::Discard { id: message })
    }

    fn command(&self, session: SessionId, command: SessionCommand) -> bool {
        self.inner
            .lock()
            .get(&session)
            .is_some_and(|live| live.session.command(command).is_ok())
    }

    fn with_send(
        &self,
        session: SessionId,
        message: ClientMessageId,
        f: impl FnOnce(&Arc<Inner>, &mut Live, u64) -> bool,
    ) -> bool {
        let mut sessions = self.inner.lock();
        let done = sessions
            .get_mut(&session)
            .is_some_and(|live| find(live, message).is_some_and(|send| f(&self.inner, live, send)));
        drop(sessions);
        self.inner.tick();
        done
    }
}
