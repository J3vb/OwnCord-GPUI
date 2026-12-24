//! The socket of one attempt: its reader and writer tasks, the `auth` frame and
//! how frames are read and queued.

use crate::session::{
    AUTH_FRAME_ROOM, DropCause, FrameReader, FrameWriter, LeaveOutcome, Live, READER_QUEUE_BYTES,
};
use owncord_proto::payloads::{Auth, ClientPayload, ServerPayload};
use owncord_proto::{ClientFrame, Envelope, RequestId};
use owncord_transport::WsEvent;
use secrecy::ExposeSecret;
use secrecy::zeroize::Zeroizing;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use tokio::sync::{Notify, OwnedSemaphorePermit, Semaphore, mpsc, oneshot};
use tokio::task::JoinSet;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

pub(in crate::session) enum Inbound {
    /// A frame, holding its share of `READER_QUEUE_BYTES` until handled.
    Text(String, OwnedSemaphorePermit),
    Activity,
    /// The last thing read: why nothing follows.
    Lost(DropCause),
}

pub(in crate::session) enum Outbound {
    Text(String),
    /// The `auth` frame: zeroized when dropped unwritten.
    Secret(Zeroizing<String>),
    /// `voice_leave`: the writer answers `reply` once the frame is written
    /// and counts it out of `leaves_unwritten`.
    Leave {
        text: String,
        reply: Option<oneshot::Sender<LeaveOutcome>>,
    },
    Ping,
    Close,
}

/// The reader: always reads, so pings are answered and the server never
/// sees a stalled consumer (G-037). Never waits on the reducer: a full
/// queue ends the attempt deliberately.
pub(in crate::session) async fn reader_task(
    mut reader: Box<dyn FrameReader>,
    tx: mpsc::Sender<Inbound>,
    cancel: CancellationToken,
    base: Instant,
    last_rx: Arc<AtomicU64>,
    overflow: Arc<Notify>,
    overflowed: Arc<AtomicBool>,
) {
    let room = Arc::new(Semaphore::new(READER_QUEUE_BYTES));
    loop {
        // Cancel safety: `FrameReader::next` is cancel-safe by contract.
        let ev = tokio::select! {
            biased;
            () = cancel.cancelled() => return,
            ev = reader.next() => ev,
        };
        let ms = u64::try_from(Instant::now().saturating_duration_since(base).as_millis())
            .unwrap_or(u64::MAX);
        last_rx.store(ms, Ordering::Release);
        let (msg, last) = match ev {
            Ok(WsEvent::Text(t)) => {
                let size = u32::try_from(t.len()).unwrap_or(u32::MAX);
                let held = Arc::clone(&room).try_acquire_many_owned(size);
                (held.ok().map(|held| Inbound::Text(t, held)), false)
            }
            Ok(WsEvent::Activity) => (Some(Inbound::Activity), false),
            Ok(WsEvent::Closed { code }) => (Some(Inbound::Lost(DropCause::Closed { code })), true),
            Err(e) => {
                tracing::info!(error = %e, "reading from the server failed");
                (Some(Inbound::Lost(DropCause::ReadFailed)), true)
            }
        };
        if msg.is_none_or(|msg| tx.try_send(msg).is_err()) {
            overflowed.store(true, Ordering::Release);
            overflow.notify_one();
            return;
        }
        if last {
            return;
        }
    }
}

/// The writer: drains its queue; a frame in flight is never cancelled (the
/// send is not a `select!` arm). Each write has the transport's 10 s
/// deadline.
pub(in crate::session) async fn writer_task(
    mut writer: Box<dyn FrameWriter>,
    mut rx: mpsc::Receiver<Outbound>,
    cancel: CancellationToken,
    failed: Arc<Notify>,
    leaves_unwritten: Arc<AtomicUsize>,
) {
    loop {
        // Cancel safety: only the receive is raced against cancellation.
        let msg = tokio::select! {
            biased;
            msg = rx.recv() => msg,
            () = cancel.cancelled() => return,
        };
        let result = match msg {
            Some(Outbound::Text(t)) => writer.send_text(t).await,
            Some(Outbound::Secret(mut t)) => writer.send_text(std::mem::take(&mut *t)).await,
            Some(Outbound::Leave { text, reply }) => {
                let r = writer.send_text(text).await;
                if r.is_ok() {
                    leaves_unwritten.fetch_sub(1, Ordering::AcqRel);
                    if let Some(reply) = reply {
                        let _ = reply.send(LeaveOutcome::Sent);
                    }
                }
                r
            }
            Some(Outbound::Ping) => writer.ping().await,
            Some(Outbound::Close) => {
                let _ = writer.close().await;
                return;
            }
            None => return,
        };
        if let Err(e) = result {
            tracing::info!(error = %e, "writing to the server failed");
            failed.notify_one();
            return;
        }
    }
}

/// Joins every task of `set`; once `kill` fires the rest are aborted first.
pub(in crate::session) async fn join_all(set: &mut JoinSet<()>, kill: &CancellationToken) {
    let mut aborted = false;
    loop {
        // Cancel safety: `cancelled` and `JoinSet::join_next` are
        // cancel-safe.
        tokio::select! {
            biased;
            () = kill.cancelled(), if !aborted => {
                aborted = true;
                set.abort_all();
            }
            next = set.join_next() => {
                if next.is_none() {
                    return;
                }
            }
        }
    }
}

/// Serialises `auth` into one buffer sized up front, so no reallocation
/// leaves a copy of the token behind. The buffer is zeroized when dropped
/// unwritten; the writer moves it into the socket.
pub(in crate::session) fn auth_text(auth: &Auth) -> Option<Zeroizing<String>> {
    let room = AUTH_FRAME_ROOM
        + auth.token.expose_secret().len()
        + auth.identity_public_key.as_ref().map_or(0, String::len);
    let mut buf = Zeroizing::new(Vec::with_capacity(room));
    serde_json::to_writer(&mut *buf, &ClientFrame::new(None, auth)).ok()?;
    match String::from_utf8(std::mem::take(&mut *buf)) {
        Ok(text) => Some(Zeroizing::new(text)),
        Err(e) => {
            // Zeroized on drop.
            let _bytes = Zeroizing::new(e.into_bytes());
            None
        }
    }
}

pub(in crate::session) fn decode<T: ServerPayload>(
    env: &Envelope<'_>,
) -> Result<T, owncord_proto::DecodeError> {
    env.decode::<T>()
}

/// Serialises and queues a frame without waiting. `false` when the writer
/// queue is full or gone.
pub(in crate::session) fn write<T: ClientPayload>(
    live: &Live,
    id: Option<RequestId>,
    payload: &T,
) -> bool {
    let Ok(text) = ClientFrame::new(id, payload).to_json() else {
        return false;
    };
    live.out.try_send(Outbound::Text(text)).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::READER_QUEUE;
    use owncord_proto::MAX_WS_MESSAGE_BYTES;
    use owncord_proto::PROTOCOL_EPOCH;
    use owncord_transport::TransportError;
    use secrecy::SecretString;

    /// A connection that only ever has large frames.
    struct Flood;

    impl FrameReader for Flood {
        fn next(&mut self) -> crate::api::BoxFuture<'_, Result<WsEvent, TransportError>> {
            Box::pin(async { Ok(WsEvent::Text("x".repeat(MAX_WS_MESSAGE_BYTES))) })
        }
    }

    #[tokio::test]
    #[expect(
        clippy::disallowed_methods,
        reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
    )]
    async fn unread_frames_end_the_attempt_at_the_byte_budget() {
        let (tx, mut rx) = mpsc::channel(READER_QUEUE);
        let overflowed = Arc::new(AtomicBool::new(false));
        reader_task(
            Box::new(Flood),
            tx,
            CancellationToken::new(),
            Instant::now(),
            Arc::default(),
            Arc::default(),
            Arc::clone(&overflowed),
        )
        .await;
        assert!(overflowed.load(Ordering::Acquire));
        let mut queued = 0;
        while let Ok(Inbound::Text(text, _)) = rx.try_recv() {
            queued += text.len();
        }
        assert_eq!(queued, READER_QUEUE_BYTES);
    }

    #[test]
    fn the_auth_frame_is_serialised_without_reallocating() {
        let token = "t".repeat(3000);
        let auth = Auth {
            token: SecretString::from(token.clone()),
            last_seq: 7,
            epoch: PROTOCOL_EPOCH,
            active_channel_id: None,
            full_state: false,
            wake: false,
            identity_public_key: None,
            features: vec![Auth::FEATURE_VOICE_ROSTER],
        };
        let room = AUTH_FRAME_ROOM + token.len();
        let text = auth_text(&auth).unwrap();
        assert_eq!(text.capacity(), room, "one buffer, never regrown");
        let v: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(v["type"], "auth");
        assert_eq!(v["payload"]["token"], token);
    }
}
