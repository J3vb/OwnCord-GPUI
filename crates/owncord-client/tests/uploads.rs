//! Files of a draft and messages sent with them, end to end against the
//! fake server's upload routes: progress, limits, the spoiler mark, uploads
//! that grew old, and what happens to a file whose message, item or session
//! goes away. The session reaches the fake server in memory under paused
//! tokio time (G-120).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]
#![allow(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]

mod common;

use common::{A, ch, connected, params, until};
use std::sync::Arc;
use std::time::Duration;

use owncord_client::types::{PicturePlace, UploadError, UploadPolicy, VoiceNote};
use owncord_client::uploads::{
    AddRefusal, Coming, MAX_ATTACHMENTS, Running, SendRefusal, UploadData, UploadFailure,
    UploadFile, UploadId, UploadItem, UploadState, Uploads,
};
use owncord_client::{Client, ClientHandle, ClientTimings, ConnectParams, TeardownKind};
use owncord_core::{
    DeltaView, FailReason, HistoryQuery, MessageRow, OutboxError, RowState, SessionCommand,
    VisiblePanes, WindowKey,
};
use owncord_proto::{ChannelId, ClientMessageId, SessionId};
use owncord_testserver::{FakeServer, ManualClock, MemConnector, UploadFault};
use owncord_voice_api::{FakeVoiceEngine, output_channel};
use tokio::time::Instant;

const MINUTE: u64 = 60_000;

fn policy() -> UploadPolicy {
    UploadPolicy {
        max_upload_bytes: 1_000_000,
        blocked_extensions: vec!["bat".into()],
        allowed_extensions: Vec::new(),
        thumbnails: false,
        staged_lifetime_seconds: Some(3600),
    }
}

fn file(name: &str) -> UploadFile {
    UploadFile {
        name: name.into(),
        data: UploadData::Bytes(Arc::from(&b"0123456789"[..])),
    }
}

/// Time for anything that should not happen to happen.
async fn settle() {
    tokio::time::sleep(Duration::from_secs(2)).await;
}

struct Rig {
    server: FakeServer,
    clock: ManualClock,
    net: Arc<MemConnector>,
    _client: Client,
    h: ClientHandle,
    up: Uploads,
    sid: SessionId,
    view: DeltaView,
}

impl Rig {
    async fn new() -> Self {
        let server = FakeServer::new();
        server.add_account(A, 7, "me");
        let clock = ManualClock::new(1_800_000_000_000);
        let (tx, rx) = output_channel();
        let engine = Arc::new(FakeVoiceEngine::new(tx));
        let client = Client::start(engine, rx, ClientTimings::default(), || {}).unwrap();
        let h = client.handle();
        let net = Arc::new(MemConnector::new(server.clone()));
        let sid = connect(&server, &net, &clock, &h).await;
        Self {
            net,
            up: h.uploads(),
            server,
            clock,
            _client: client,
            h,
            sid,
            view: DeltaView::default(),
        }
    }

    fn add(&self, name: &str) -> UploadId {
        self.add_to(ch(1), name).unwrap()
    }

    fn add_to(&self, channel: ChannelId, name: &str) -> Result<UploadId, AddRefusal> {
        self.up
            .add(self.sid, channel, file(name), &policy(), Some(true))
    }

    fn draft(&self) -> Vec<UploadItem> {
        self.up.draft(self.sid, ch(1))
    }

    fn states(&self) -> Vec<UploadState> {
        self.draft().into_iter().map(|i| i.state).collect()
    }

    async fn uploaded(&self) {
        until("uploads done", || {
            self.states().iter().all(|s| *s == UploadState::Done)
        })
        .await;
    }

    async fn send(&self, text: &str) -> ClientMessageId {
        self.up
            .send(self.sid, ch(1), text.into(), None)
            .unwrap()
            .await
            .unwrap()
            .unwrap()
    }

    /// The row of `id` in channel 1, as a view has it now.
    fn row(&mut self, id: ClientMessageId) -> Option<Arc<MessageRow>> {
        let groups = self.h.deltas().take_all();
        self.view.apply_all(groups.iter());
        self.view
            .windows
            .get(&WindowKey(ch(1)))?
            .iter()
            .find(|r| r.client_message_id == Some(id))
            .cloned()
    }

    async fn delivery(&mut self, id: ClientMessageId, want: RowState) -> Arc<MessageRow> {
        let end = Instant::now() + Duration::from_secs(120);
        loop {
            let row = self.row(id);
            if let Some(row) = row.as_ref().filter(|r| r.state == want) {
                return Arc::clone(row);
            }
            assert!(Instant::now() < end, "never {want:?}: {row:?}");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    fn sent(&self) -> usize {
        self.server.client_frames("chat_send").len()
    }

    async fn connected(&self) {
        connected(&self.h, self.sid).await;
    }
}

async fn connect(
    server: &FakeServer,
    net: &Arc<MemConnector>,
    clock: &ManualClock,
    h: &ClientHandle,
) -> SessionId {
    let sid = h
        .connect(ConnectParams {
            connector: Arc::clone(net) as _,
            clock: Arc::new(clock.clone()),
            ..params(server, A)
        })
        .await
        .unwrap();
    connected(h, sid).await;
    h.navigate(VisiblePanes {
        session_id: Some(sid),
        main_channel: Some(ch(1)),
        ..VisiblePanes::default()
    });
    sid
}

/// The files are uploaded as they are added, the message carries their ids
/// in order, and its row ends as the stored message with them.
#[tokio::test(start_paused = true)]
async fn files_go_out_with_a_message_without_text() {
    let mut r = Rig::new().await;
    r.add("a.png");
    r.add("b.png");
    r.uploaded().await;
    assert_eq!(r.server.staged_bytes("upload-1").unwrap(), b"0123456789");
    assert_eq!(
        r.up.send(r.sid, ch(2), "x".into(), None).unwrap_err(),
        SendRefusal::NoFiles
    );
    let id = r.send("").await;
    assert!(r.draft().is_empty(), "the draft is free at once");
    let row = r.delivery(id, RowState::Delivered).await;
    assert_eq!(row.attachments.len(), 2);
    let stored = *r.server.message_ids(1).last().unwrap();
    assert_eq!(r.server.attachment_ids(stored), ["upload-1", "upload-2"]);
    settle().await;
    assert!(r.server.withdrawn_uploads().is_empty());
    assert!(r.up.sending(r.sid, id).is_empty());
}

/// Every conversation has a draft of its own, whatever is on screen.
#[tokio::test(start_paused = true)]
async fn drafts_belong_to_a_conversation() {
    let r = Rig::new().await;
    r.server.script_uploads([UploadFault::HoldBody]);
    r.add("main.png");
    r.add_to(ch(2), "thread.png").unwrap();
    until("half", || {
        r.states() == [UploadState::Uploading { sent: 5, total: 10 }]
    })
    .await;
    r.h.navigate(VisiblePanes {
        session_id: Some(r.sid),
        main_channel: Some(ch(2)),
        ..VisiblePanes::default()
    });
    settle().await;
    r.server.release_uploads();
    r.uploaded().await;
    assert_eq!(r.draft()[0].name, "main.png");
    let other = r.up.draft(r.sid, ch(2));
    assert_eq!(other.len(), 1);
    assert_eq!(other[0].name, "thread.png");
}

/// Each reason a file is refused is told apart, and nothing of it is sent.
#[tokio::test(start_paused = true)]
async fn refusals_are_told_apart() {
    let r = Rig::new().await;
    let add = |p: &UploadPolicy, can| r.up.add(r.sid, ch(1), file("a.png"), p, can);
    let off = UploadPolicy {
        max_upload_bytes: 0,
        ..policy()
    };
    assert_eq!(add(&off, None), Err(AddRefusal::Disabled));
    assert_eq!(add(&policy(), Some(false)), Err(AddRefusal::NotAllowed));

    let blocked = r.add("run.pdf.BAT");
    let small = UploadPolicy {
        max_upload_bytes: 9,
        ..policy()
    };
    add(&small, None).unwrap();
    let path = std::env::temp_dir().join(format!("oc-upload-{}.png", std::process::id()));
    std::fs::write(&path, [0; 10]).unwrap();
    let on_disk = UploadFile::at(path.clone()).unwrap();
    r.up.add(r.sid, ch(1), on_disk, &small, None).unwrap();
    let big = UploadState::Failed(UploadFailure::TooLarge { max: 9 });
    until("sizes checked", || {
        r.states()[1..] == [big.clone(), big.clone()]
    })
    .await;
    std::fs::remove_file(&path).unwrap();
    assert_eq!(
        r.states()[0],
        UploadState::Failed(UploadFailure::BlockedType {
            extension: "bat".into()
        })
    );
    r.up.retry(r.sid, blocked);
    settle().await;
    assert!(r.server.upload_names().is_empty());
    assert_eq!(
        r.up.send(r.sid, ch(1), "x".into(), None).unwrap_err(),
        SendRefusal::FailedFile
    );

    // The refused ones take no place.
    for _ in 0..MAX_ATTACHMENTS {
        r.add("a.png");
    }
    assert_eq!(r.add_to(ch(1), "a.png"), Err(AddRefusal::TooMany));
    assert!(r.add_to(ch(2), "a.png").is_ok(), "another draft has room");
    let nowhere = SessionId::new(9_999).unwrap();
    assert_eq!(
        r.up.add(nowhere, ch(1), file("a.png"), &policy(), None),
        Err(AddRefusal::NoSession)
    );
}

/// Bytes on their way are read as long as a draft waits for them: not for a
/// file that was removed, and not for one it did not take. Those that never
/// come fail for good.
#[tokio::test(start_paused = true)]
async fn bytes_nobody_waits_for_are_given_up() {
    let r = Rig::new().await;
    let paste = || {
        let (arrival, coming) = Coming::new();
        let file = UploadFile {
            name: "image.png".into(),
            data: UploadData::Coming(coming),
        };
        let id = r.up.add(r.sid, ch(1), file, &policy(), None);
        (tokio::spawn(arrival.bring_from(std::future::pending())), id)
    };
    let (reading, id) = paste();
    settle().await;
    assert!(!reading.is_finished(), "its tile waits");
    r.up.remove(r.sid, id.unwrap());
    until("given up", || reading.is_finished()).await;

    let (reading, id) = paste();
    reading.abort();
    let failed = UploadState::Failed(UploadFailure::NeverCame);
    until("failed", || r.states() == [failed.clone()]).await;
    r.up.retry(r.sid, id.unwrap());
    assert_eq!(r.states(), [failed]);

    for _ in 0..MAX_ATTACHMENTS {
        r.add("a.png");
    }
    let (reading, id) = paste();
    assert_eq!(id, Err(AddRefusal::TooMany));
    until("given up at once", || reading.is_finished()).await;
}

/// A new policy of the server holds for the files not sent yet: one it
/// refuses now fails and leaves the server, also one of a sent message that
/// waits, and one that is allowed again goes up.
#[tokio::test(start_paused = true)]
async fn a_new_policy_holds_for_files_not_sent_yet() {
    let mut r = Rig::new().await;
    r.add("a.png");
    r.add("b.zip");
    r.uploaded().await;
    let no_zip = UploadPolicy {
        blocked_extensions: vec!["zip".into()],
        ..policy()
    };
    r.up.apply_policy(r.sid, &no_zip);
    let blocked = UploadState::Failed(UploadFailure::BlockedType {
        extension: "zip".into(),
    });
    assert_eq!(r.states(), [UploadState::Done, blocked.clone()]);
    until("withdrawn", || r.server.withdrawn_uploads() == ["upload-2"]).await;
    assert_eq!(
        r.up.send(r.sid, ch(1), String::new(), None).unwrap_err(),
        SendRefusal::FailedFile
    );

    r.up.apply_policy(r.sid, &policy());
    r.uploaded().await;
    assert_eq!(r.up.running(), Running::default());

    r.server.script_uploads([UploadFault::HoldBody]);
    r.add("c.png");
    let m = r.send("hi").await;
    until("running", || r.up.running().messages).await;
    assert!(!r.up.running().drafts);
    r.up.apply_policy(r.sid, &no_zip);
    r.delivery(m, RowState::Failed(FailReason::UploadFailed))
        .await;
    assert_eq!(r.up.sending(r.sid, m)[1].state, blocked);
    assert_eq!(r.sent(), 0);

    // Allowed again: the user's Retry sends it.
    r.up.apply_policy(r.sid, &policy());
    assert!(r.up.resend(r.sid, m));
    r.delivery(m, RowState::Delivered).await;
    assert_eq!(r.sent(), 1);
    assert!(r.up.discard_send(r.sid, m), "nothing is left to discard");
}

/// Ten uploads run at once; the rest wait for a place.
#[tokio::test(start_paused = true)]
async fn uploads_over_the_limit_wait_their_turn() {
    let r = Rig::new().await;
    r.server.script_uploads([UploadFault::HoldBody; 10]);
    for n in 0..12 {
        r.add_to(ch(1 + n / 6), "a.png").unwrap();
    }
    until("ten running", || r.server.running_uploads().0 == 10).await;
    settle().await;
    let waiting = |c| {
        let d = r.up.draft(r.sid, ch(c));
        d.iter().filter(|i| i.state == UploadState::Waiting).count()
    };
    assert_eq!(waiting(1) + waiting(2), 2);
    r.server.release_uploads();
    until("all done", || r.server.staged_uploads().len() == 12).await;
    assert_eq!(r.server.running_uploads(), (0, 10));
}

/// Edge case (a): the connection drops in the middle of an upload. The file
/// fails, a retry sends it whole, and the message goes out once.
#[tokio::test(start_paused = true)]
async fn a_dropped_upload_fails_and_a_retry_works() {
    let mut r = Rig::new().await;
    r.server
        .script_uploads([UploadFault::Fail(UploadError::Network)]);
    let id = r.add("a.png");
    until("failed", || {
        r.states()
            == [UploadState::Failed(UploadFailure::Upload(
                UploadError::Network,
            ))]
    })
    .await;
    r.up.retry(r.sid, id);
    r.uploaded().await;
    assert_eq!(r.server.staged_bytes("upload-1").unwrap().len(), 10);
    let m = r.send("hi").await;
    r.delivery(m, RowState::Delivered).await;
    settle().await;
    assert_eq!(r.sent(), 1);
}

/// Edge case (a): the same while the message already waits. Its other files
/// stop, the row fails, and Retry uploads only what is missing.
#[tokio::test(start_paused = true)]
async fn a_failed_upload_fails_its_message_until_a_retry() {
    let mut r = Rig::new().await;
    r.add("done.png");
    r.uploaded().await;
    r.server.script_uploads([
        UploadFault::HoldBody,
        UploadFault::Fail(UploadError::QuotaFull),
    ]);
    r.add("held.png");
    r.add("full.png");
    let m = r.send("hi").await;
    r.delivery(m, RowState::Failed(FailReason::UploadFailed))
        .await;
    let states: Vec<_> =
        r.up.sending(r.sid, m)
            .into_iter()
            .map(|i| i.state)
            .collect();
    assert_eq!(
        states,
        [
            UploadState::Done,
            UploadState::Failed(UploadFailure::Cancelled),
            UploadState::Failed(UploadFailure::Upload(UploadError::QuotaFull)),
        ]
    );
    settle().await;
    assert_eq!((r.sent(), r.server.running_uploads().0), (0, 0));

    assert!(r.up.retry_send(r.sid, m));
    r.delivery(m, RowState::Delivered).await;
    assert_eq!(r.sent(), 1);
    assert_eq!(
        r.server.upload_names(),
        ["done.png", "held.png", "full.png", "held.png", "full.png"]
    );
    assert!(r.server.withdrawn_uploads().is_empty());
}

/// Edge case (a): the session ends in the middle of an upload. The upload
/// ends with it and the next session starts with nothing.
#[tokio::test(start_paused = true)]
async fn a_session_end_stops_its_uploads_and_the_next_has_none() {
    let mut r = Rig::new().await;
    r.server
        .script_uploads([UploadFault::HoldBody, UploadFault::HoldBody]);
    r.add("sent.png");
    let m = r.send("old").await;
    let left = r.add("left.png");
    until("two running", || r.server.running_uploads().0 == 2).await;
    r.h.teardown(r.sid, TeardownKind::SignOut).await;
    until("uploads ended", || r.server.running_uploads().0 == 0).await;

    let old = r.sid;
    r.h.ack_session_ended(old);
    r.sid = connect(&r.server, &r.net, &r.clock, &r.h).await;
    r.server.release_uploads();
    r.up.retry(old, left);
    assert!(!r.up.retry_send(old, m));
    settle().await;
    assert!(r.up.draft(old, ch(1)).is_empty() && r.draft().is_empty());
    assert!(r.up.sending(r.sid, m).is_empty());
    assert_eq!(r.sent(), 0);
    assert!(r.server.staged_uploads().is_empty());
    assert_eq!(r.add_to(ch(1), "new.png").map(|_| ()), Ok(()));
    r.uploaded().await;
    let m = r.send("new").await;
    r.delivery(m, RowState::Delivered).await;
    assert_eq!(r.sent(), 1);
}

/// Edge case (a): the connection drops before the acknowledgement. The
/// message is sent again, once, under its id, and the server keeps one.
#[tokio::test(start_paused = true)]
async fn a_reconnect_does_not_store_a_message_with_files_twice() {
    let mut r = Rig::new().await;
    let before = r.server.message_ids(1).len();
    r.add("a.png");
    r.uploaded().await;
    r.server.script(|s| s.swallow_sends = true);
    let m = r.send("hi").await;
    until("written", || r.sent() == 1).await;
    r.server.script(|s| s.swallow_sends = false);
    r.server.cut_all();
    r.delivery(m, RowState::Delivered).await;
    r.connected().await;
    r.server.cut_all();
    settle().await;
    r.connected().await;
    settle().await;
    assert_eq!(r.sent(), 2);
    assert_eq!(r.server.message_ids(1).len(), before + 1);
    let ids: Vec<_> = r
        .server
        .client_frames("chat_send")
        .iter()
        .map(|f| f["payload"]["client_message_id"].clone())
        .collect();
    assert_eq!(ids[0], ids[1]);
    assert!(r.server.withdrawn_uploads().is_empty());
}

/// Edge case (a): the server stored the message with its files and the
/// connection drops before it could say so. Whether the client then resumes
/// or starts over, there is one message with its files, none of them is back
/// in the draft and none is withdrawn.
#[tokio::test(start_paused = true)]
async fn a_lost_acknowledgement_keeps_the_message_and_its_files() {
    for full in [false, true] {
        let mut r = Rig::new().await;
        let before = r.server.message_ids(1).len();
        r.add("a.png");
        r.add("b.png");
        r.uploaded().await;
        r.server.script(|s| {
            s.cut_before_ack = true;
            s.force_full = full;
        });
        let m = r.send("hi").await;
        until("sent again", || r.sent() == 2).await;
        settle().await;
        assert_eq!(r.sent(), 2, "full: {full}");
        let _ = r.row(m);
        let rows = &r.view.windows[&WindowKey(ch(1))];
        let mine: Vec<_> = rows.iter().filter(|x| &*x.content == "hi").collect();
        assert_eq!(mine.len(), 1, "full: {full}");
        assert_eq!(mine[0].state, RowState::Delivered);
        assert_eq!(mine[0].attachments.len(), 2);
        let ids = r.server.message_ids(1);
        assert_eq!(ids.len(), before + 1);
        let stored = *ids.last().unwrap();
        assert_eq!(r.server.attachment_ids(stored), ["upload-1", "upload-2"]);
        assert!(r.draft().is_empty() && r.up.sending(r.sid, m).is_empty());
        assert!(r.server.withdrawn_uploads().is_empty());
    }
}

/// A message that never got onto the wire is not lost when its uploads grow
/// old meanwhile: they go up again and it goes out.
#[tokio::test(start_paused = true)]
async fn a_message_never_sent_gets_new_uploads_when_its_own_lapse() {
    let mut r = Rig::new().await;
    r.add("a.png");
    r.uploaded().await;
    // Fill the writer's queue, so the message's frame has no place.
    r.net.stall_writes(true);
    for n in 0..300 {
        r.h.navigate(VisiblePanes {
            session_id: Some(r.sid),
            main_channel: Some(ch(1 + n % 2)),
            ..VisiblePanes::default()
        });
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    let m = r.send("hi").await;
    until("released", || r.up.sending(r.sid, m).is_empty()).await;
    r.clock.jump(51 * MINUTE);
    r.net.stall_writes(false);
    r.server.cut_all();
    r.delivery(m, RowState::Delivered).await;
    let sends = r.server.client_frames("chat_send");
    assert_eq!(sends.len(), 1);
    assert_eq!(
        sends[0]["payload"]["attachments"],
        serde_json::json!(["upload-2"])
    );
    assert_eq!(r.server.withdrawn_uploads(), ["upload-1"]);
}

/// The server has no room for an upload for a while: the file waits without
/// holding a place, and its message goes out once, with all of its files.
#[tokio::test(start_paused = true)]
async fn a_rate_limited_upload_waits_and_its_message_goes_out_whole() {
    let mut r = Rig::new().await;
    let busy = |s| {
        UploadFault::Fail(UploadError::RateLimited {
            retry_after: Some(Duration::from_secs(s)),
        })
    };
    r.server.script_uploads([busy(30)]);
    r.add("slow.png");
    until("tried", || r.server.upload_names().len() == 1).await;
    r.add("b.png");
    let start = Instant::now();
    let m = r.send("hi").await;
    settle().await;
    let states: Vec<_> =
        r.up.sending(r.sid, m)
            .into_iter()
            .map(|i| i.state)
            .collect();
    assert_eq!(states, [UploadState::Waiting, UploadState::Done]);
    assert_eq!((r.sent(), r.server.running_uploads().0), (0, 0));
    let row = r.delivery(m, RowState::Delivered).await;
    assert!(start.elapsed() >= Duration::from_secs(29));
    assert_eq!(row.attachments.len(), 2);
    settle().await;
    assert_eq!(r.sent(), 1);

    // A spoiler change waits too, however long the server says, and removing
    // the file ends the wait.
    let id = r.add("c.png");
    r.uploaded().await;
    r.server.script_uploads([busy(86_400), busy(30)]);
    r.up.toggle_spoiler(r.sid, id);
    until("waits", || r.server.upload_names().len() == 5).await;
    settle().await;
    assert_eq!(r.states(), [UploadState::Waiting]);
    tokio::time::sleep(Duration::from_secs(60)).await;
    assert_eq!(r.server.upload_names().len(), 6);
    r.up.remove(r.sid, id);
    tokio::time::sleep(Duration::from_secs(60)).await;
    assert_eq!(r.server.upload_names().len(), 6);
    assert!(r.server.staged_uploads().is_empty());
}

/// An old copy goes even when the upload that replaces it ends before it
/// began.
#[tokio::test(start_paused = true)]
async fn an_old_copy_goes_when_its_replacement_never_starts() {
    let mut r = Rig::new().await;
    let path = std::env::temp_dir().join(format!("oc-upload-old-{}.png", std::process::id()));
    std::fs::write(&path, [0; 10]).unwrap();
    let on_disk = UploadFile::at(path.clone()).unwrap();
    r.up.add(r.sid, ch(1), on_disk, &policy(), None).unwrap();
    r.uploaded().await;
    std::fs::remove_file(&path).unwrap();
    r.clock.jump(51 * MINUTE);
    let m = r.send("hi").await;
    r.delivery(m, RowState::Failed(FailReason::UploadFailed))
        .await;
    until("withdrawn", || r.server.withdrawn_uploads() == ["upload-1"]).await;
}

/// A message whose files finish while the connection is down waits for it.
#[tokio::test(start_paused = true)]
async fn files_done_while_offline_go_out_once_connected() {
    let mut r = Rig::new().await;
    r.server.script_uploads([UploadFault::HoldBody]);
    r.add("a.png");
    let m = r.send("hi").await;
    r.server.script(|s| {
        s.busy = 1;
        s.busy_ms = 5_000;
    });
    r.server.cut_all();
    r.server.release_uploads();
    until("uploaded", || r.server.staged_uploads().len() == 1).await;
    assert_eq!(r.sent(), 0);
    r.delivery(m, RowState::Delivered).await;
    settle().await;
    assert_eq!(r.sent(), 1);
}

/// Edge case (b): the user removes an item while the server's reply is on
/// its way. The file is withdrawn and the next message goes without it.
#[tokio::test(start_paused = true)]
async fn a_file_removed_while_its_upload_finishes_is_withdrawn() {
    let mut r = Rig::new().await;
    r.server.script_uploads([UploadFault::HoldReply]);
    let gone = r.add("gone.png");
    r.add("kept.png");
    until("both stored", || r.server.staged_uploads().len() == 2).await;
    r.up.remove(r.sid, gone);
    assert_eq!(r.draft().len(), 1);
    let m = r.send("hi").await;
    r.server.release_uploads();
    let row = r.delivery(m, RowState::Delivered).await;
    assert_eq!(row.attachments.len(), 1);
    assert_eq!(row.attachments[0].filename, "kept.png");
    until("withdrawn", || r.server.withdrawn_uploads() == ["upload-1"]).await;
    assert!(r.server.staged_uploads().is_empty());
}

/// Edge case (b), earlier and later: removed half way, nothing is stored;
/// removed once done, the file is withdrawn.
#[tokio::test(start_paused = true)]
async fn a_removed_file_leaves_nothing_on_the_server() {
    let r = Rig::new().await;
    r.server.script_uploads([UploadFault::HoldBody]);
    let half = r.add("half.png");
    until("half", || r.server.running_uploads().0 == 1).await;
    r.up.remove(r.sid, half);
    until("ended", || r.server.running_uploads().0 == 0).await;
    let done = r.add("done.png");
    r.uploaded().await;
    r.up.remove(r.sid, done);
    until("withdrawn", || r.server.withdrawn_uploads() == ["upload-1"]).await;
    assert!(r.server.staged_uploads().is_empty() && r.draft().is_empty());
}

/// The row of a message on its way has its files' progress; cancelling
/// fails the row, and discarding it takes its files off the server.
#[tokio::test(start_paused = true)]
async fn a_waiting_message_shows_progress_and_can_be_cancelled() {
    let mut r = Rig::new().await;
    r.add("done.png");
    r.uploaded().await;
    r.server.script_uploads([UploadFault::HoldBody]);
    r.add("half.png");
    let m = r.send("hi").await;
    let row = r.delivery(m, RowState::Pending).await;
    assert_eq!(row.attachments.len(), 2);
    until("half", || {
        r.up.sending(r.sid, m)[1].state == UploadState::Uploading { sent: 5, total: 10 }
    })
    .await;

    assert!(r.up.cancel_send(r.sid, m));
    r.delivery(m, RowState::Failed(FailReason::UploadCancelled))
        .await;
    assert!(!r.up.cancel_send(r.sid, m), "nothing runs any more");
    until("ended", || r.server.running_uploads().0 == 0).await;

    let session = r.h.session(r.sid).unwrap();
    session.command(SessionCommand::Discard { id: m }).unwrap();
    until("withdrawn", || r.server.withdrawn_uploads() == ["upload-1"]).await;
    settle().await;
    assert!(r.row(m).is_none());
    assert!(r.up.sending(r.sid, m).is_empty() && r.draft().is_empty());
    assert!(!r.up.retry_send(r.sid, m));
    assert_eq!(r.sent(), 0);
}

/// The spoiler mark is the name: the file goes up again under the new one,
/// and the old copy goes only when that landed.
#[tokio::test(start_paused = true)]
async fn the_spoiler_mark_uploads_the_file_under_its_new_name() {
    let r = Rig::new().await;
    let id = r.add("a.png");
    r.uploaded().await;
    r.server
        .script_uploads([UploadFault::Fail(UploadError::Network)]);
    r.up.toggle_spoiler(r.sid, id);
    until("failed", || matches!(r.states()[0], UploadState::Failed(_))).await;
    assert_eq!(r.server.staged_uploads(), ["upload-1"], "nothing lost yet");
    r.up.retry(r.sid, id);
    r.uploaded().await;
    until("old copy gone", || {
        r.server.staged_uploads() == ["upload-2"]
    })
    .await;
    assert_eq!(r.draft()[0].name, "SPOILER_a.png");
    r.up.toggle_spoiler(r.sid, id);
    r.uploaded().await;
    assert_eq!(
        r.server.upload_names(),
        ["a.png", "SPOILER_a.png", "SPOILER_a.png", "a.png"]
    );
    // Changing back before the new copy landed takes the old one up again.
    r.server
        .script_uploads([UploadFault::Fail(UploadError::Network)]);
    r.up.toggle_spoiler(r.sid, id);
    until("failed", || matches!(r.states()[0], UploadState::Failed(_))).await;
    r.up.toggle_spoiler(r.sid, id);
    assert_eq!(r.states(), [UploadState::Done]);
    r.server.script_uploads([UploadFault::HoldReply]);
    r.up.toggle_spoiler(r.sid, id);
    until("stored", || r.server.staged_uploads().len() == 2).await;
    r.up.toggle_spoiler(r.sid, id);
    assert_eq!(r.states(), [UploadState::Done]);
    r.server.release_uploads();
    until("late copy gone", || {
        r.server.staged_uploads() == ["upload-3"]
    })
    .await;
    assert_eq!(r.draft()[0].name, "a.png");
    // Removed with an old copy still there: both go.
    r.server.script_uploads([UploadFault::HoldBody]);
    r.up.toggle_spoiler(r.sid, id);
    r.up.remove(r.sid, id);
    until("all gone", || r.server.staged_uploads().is_empty()).await;
}

/// An upload the server may have forgotten is not sent: its old id is
/// withdrawn and the file goes up again first.
#[tokio::test(start_paused = true)]
async fn an_old_upload_goes_up_again_before_it_is_sent() {
    let mut r = Rig::new().await;
    r.add("a.png");
    r.uploaded().await;
    r.clock.jump(49 * MINUTE);
    r.add("b.png");
    r.uploaded().await;
    r.clock.jump(2 * MINUTE);
    let m = r.send("hi").await;
    r.delivery(m, RowState::Delivered).await;
    let stored = *r.server.message_ids(1).last().unwrap();
    assert_eq!(r.server.attachment_ids(stored), ["upload-3", "upload-2"]);
    assert_eq!(r.server.withdrawn_uploads(), ["upload-1"]);
}

/// Files the server could not attach come back to the draft as failed, to
/// retry or remove; a message of nothing else leaves no row.
#[tokio::test(start_paused = true)]
async fn a_file_that_was_not_attached_returns_to_the_draft() {
    let mut r = Rig::new().await;
    r.add("a.png");
    let b = r.add("b.png");
    r.uploaded().await;
    r.server.sweep_upload("upload-2");
    let m = r.send("hi").await;
    let row = r.delivery(m, RowState::Delivered).await;
    assert_eq!(row.attachments.len(), 1);
    until("b is back", || r.draft().len() == 1).await;
    assert_eq!(r.draft()[0].id, b);
    assert_eq!(
        r.states(),
        [UploadState::Failed(UploadFailure::NotAttached)]
    );
    r.up.retry(r.sid, b);
    r.uploaded().await;
    r.server.sweep_upload("upload-3");
    let m = r.send("").await;
    until("b is back again", || r.draft().len() == 1).await;
    settle().await;
    assert!(r.row(m).is_none());
}

/// The same when the connection drops before the server could name the file:
/// the answer to the second send, or the message itself, tells.
#[tokio::test(start_paused = true)]
async fn a_file_left_out_returns_after_a_lost_acknowledgement() {
    for full in [false, true] {
        let r = Rig::new().await;
        r.add("a.png");
        let b = r.add("b.png");
        r.uploaded().await;
        r.server.sweep_upload("upload-2");
        r.server.script(|s| {
            s.cut_before_ack = true;
            s.force_full = full;
        });
        let _ = r.send("hi").await;
        until("b is back", || r.draft().len() == 1).await;
        assert_eq!(r.draft()[0].id, b, "full: {full}");
        assert_eq!(
            r.states(),
            [UploadState::Failed(UploadFailure::NotAttached)]
        );
    }
}

/// A message the outbox does not take leaves its files in the draft.
#[tokio::test(start_paused = true)]
async fn a_message_that_is_not_taken_keeps_its_files() {
    let r = Rig::new().await;
    r.add("a.png");
    r.uploaded().await;
    let long = "x".repeat(owncord_client::types::MAX_MESSAGE_CHARS + 1);
    assert_eq!(
        r.up.send(r.sid, ch(1), long, None).unwrap_err(),
        SendRefusal::TooLong
    );
    let session = r.h.session(r.sid).unwrap();
    r.server.script(|s| s.swallow_sends = true);
    let mut full = false;
    while !full {
        let t = session.send_message(ch(2), "x".into()).unwrap();
        full = matches!(t.result.await.unwrap(), Err(OutboxError::Full));
    }
    let answer = r.up.send(r.sid, ch(1), "hi".into(), None).unwrap().await;
    assert_eq!(answer.unwrap(), Err(OutboxError::Full));
    assert_eq!(r.states(), [UploadState::Done]);
    settle().await;
    assert!(r.server.withdrawn_uploads().is_empty());
}

/// A profile picture goes to the server as it was given, one removed is
/// sent as such, a refusal is told, and an ended session answers at once.
#[tokio::test(start_paused = true)]
async fn a_picture_is_set_and_removed() {
    let r = Rig::new().await;
    let set =
        |place, bytes: Option<&'static [u8]>| r.up.set_picture(r.sid, place, bytes.map(Arc::from));
    set(PicturePlace::Avatar, Some(b"face")).await.unwrap();
    set(PicturePlace::GroupIcon(5), None).await.unwrap();
    assert_eq!(
        r.server.pictures(),
        [
            (PicturePlace::Avatar, Some(b"face".to_vec())),
            (PicturePlace::GroupIcon(5), None),
        ]
    );
    r.server.fail_next_picture(UploadError::Refused(405));
    let refused = set(PicturePlace::Banner, Some(b"strip")).await;
    assert_eq!(refused, Err(UploadError::Refused(405)));

    r.h.teardown(r.sid, TeardownKind::SignOut).await;
    let gone = set(PicturePlace::Avatar, Some(b"late")).await;
    assert_eq!(gone, Err(UploadError::Network));
    assert_eq!(r.server.pictures().len(), 2);
}

fn voice() -> UploadFile {
    let note = VoiceNote {
        duration_ms: 1_500,
        waveform: "_wA".into(),
    };
    UploadFile {
        name: "voice-message.ogg".into(),
        data: UploadData::Voice(Arc::from(&b"0123456789"[..]), note),
    }
}

/// A voice message goes out by itself: the text and the files of the draft
/// stay, and its length and loudness come back on the stored message. One that
/// fails keeps the recording for a retry.
#[tokio::test(start_paused = true)]
async fn a_voice_message_goes_out_beside_the_draft_and_survives_a_failure() {
    let mut r = Rig::new().await;
    r.add("a.png");
    r.uploaded().await;
    r.server
        .script_uploads([UploadFault::Fail(UploadError::Network)]);
    let sent = |r: &Rig| r.up.send_file(r.sid, ch(1), voice(), &policy(), None);
    let m = sent(&r).unwrap().await.unwrap().unwrap();
    r.delivery(m, RowState::Failed(FailReason::UploadFailed))
        .await;
    assert_eq!(r.draft().len(), 1, "the draft keeps its own file only");

    assert!(r.up.retry_send(r.sid, m));
    let row = r.delivery(m, RowState::Delivered).await;
    assert_eq!(row.attachments.len(), 1);
    let stored = HistoryQuery::Message(row.server_id().unwrap());
    let page = r.server.history().fetch(ch(1), stored).await.unwrap();
    let a = &page.messages[0].attachments[0];
    assert_eq!(a.duration_ms, Some(1_500));
    assert_eq!(a.waveform.as_deref(), Some("_wA"));
    assert_eq!(r.states(), [UploadState::Done]);
    settle().await;
    assert!(r.server.withdrawn_uploads().is_empty());

    let mut small = policy();
    small.max_upload_bytes = 9;
    assert_eq!(
        voice().refused_by(&small),
        Some(UploadFailure::TooLarge { max: 9 })
    );
    let refused = r.up.send_file(r.sid, ch(1), voice(), &small, None);
    assert_eq!(refused.unwrap_err(), SendRefusal::FailedFile);
}

/// The outbox has no room: the recording is in the draft, still a voice
/// message.
#[tokio::test(start_paused = true)]
async fn a_voice_message_that_is_not_taken_waits_in_the_draft() {
    let r = Rig::new().await;
    let session = r.h.session(r.sid).unwrap();
    r.server.script(|s| s.swallow_sends = true);
    let mut full = false;
    while !full {
        let t = session.send_message(ch(2), "x".into()).unwrap();
        full = matches!(t.result.await.unwrap(), Err(OutboxError::Full));
    }
    let answer = r.up.send_file(r.sid, ch(1), voice(), &policy(), None);
    assert_eq!(answer.unwrap().await.unwrap(), Err(OutboxError::Full));
    r.uploaded().await;
    assert_eq!(r.draft()[0].data, voice().data);
}
