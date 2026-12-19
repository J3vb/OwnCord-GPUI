//! Message actions through the session command path against the fake
//! server: edit, delete, reactions (shown at once, undone on a refusal)
//! and pins.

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

use std::sync::Arc;
use std::time::Duration;

use owncord_core::actions::{ActionOutcome, MessageAction};
use owncord_core::{
    ConnectionState, DeltaView, MessageRow, ReplySnippet, ReplyTo, ServerSession, SessionCommand,
    SessionConfig, SessionHandle, SessionParams, SharedAccumulator, VisiblePanes, WindowKey,
    new_request_id,
};
use owncord_proto::payloads::ReactionAction;
use owncord_proto::{ChannelId, MessageId, SessionId, WsErrorCode};
use owncord_testserver::{FakeServer, ManualClock, MemConnector};
use secrecy::SecretString;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

const TOKEN: &str = "device-a";
const ME: i64 = 7;
const OTHER: i64 = 2;

fn ch() -> ChannelId {
    ChannelId::new(1).unwrap()
}

fn w() -> WindowKey {
    WindowKey(ch())
}

struct Harness {
    session: Option<ServerSession>,
    handle: SessionHandle,
    acc: Arc<SharedAccumulator>,
    view: DeltaView,
    _panes: watch::Sender<VisiblePanes>,
    _voice: mpsc::Receiver<owncord_core::VoiceSignal>,
}

impl Harness {
    async fn connected(server: &FakeServer) -> Self {
        let sid = SessionId::new(1).unwrap();
        let acc = Arc::new(SharedAccumulator::new(|| {}));
        let (voice_tx, voice) = mpsc::channel(16);
        let (panes, panes_rx) = watch::channel(VisiblePanes {
            session_id: Some(sid),
            main_channel: Some(ch()),
            window_focused: true,
            main_at_bottom: true,
            ..VisiblePanes::default()
        });
        let session = ServerSession::spawn(SessionParams {
            session_id: sid,
            token: SecretString::from(TOKEN),
            identity_public_key: None,
            config: SessionConfig::default(),
            connector: Arc::new(MemConnector::new(server.clone())),
            history: server.history_for(ME),
            dms: server.dms(),
            assets: server.assets(),
            profile_source: server.profile(),
            clock: Arc::new(ManualClock::new(1_800_000_000_000)),
            sink: acc.clone(),
            alerts: None,
            voice: voice_tx,
            panes: panes_rx,
            first_sign_in: false,
            leave_owed: false,
            rng_seed: Some(42),
            parent: CancellationToken::new(),
        });
        let mut h = Self {
            handle: session.handle(),
            session: Some(session),
            acc,
            view: DeltaView::default(),
            _panes: panes,
            _voice: voice,
        };
        h.until("connected", |h| {
            matches!(
                *h.handle.state().borrow(),
                ConnectionState::Connected { .. }
            )
        })
        .await;
        h
    }

    fn row(&mut self, id: i64) -> Option<Arc<MessageRow>> {
        let groups = self.acc.take_all();
        self.view.apply_all(groups.iter());
        self.view
            .windows
            .get(&w())?
            .iter()
            .find(|r| r.server_id().map(MessageId::get) == Some(id))
            .cloned()
    }

    fn chips(&mut self, id: i64) -> Vec<(String, u32, bool)> {
        self.row(id).map_or_else(Vec::new, |r| {
            r.reactions
                .iter()
                .map(|r| (r.emoji.to_string(), r.count, r.me))
                .collect()
        })
    }

    fn act(&self, id: i64, action: MessageAction) -> oneshot::Receiver<ActionOutcome> {
        let (reply, rx) = oneshot::channel();
        self.handle
            .command(SessionCommand::Act {
                request: new_request_id(),
                channel: ch(),
                message: MessageId::new(id).unwrap(),
                action,
                reply,
            })
            .unwrap();
        rx
    }

    async fn until(&mut self, what: &str, mut f: impl FnMut(&mut Self) -> bool) {
        let end = Instant::now() + Duration::from_secs(60);
        while !f(self) {
            assert!(Instant::now() < end, "timed out waiting for {what}");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    async fn finish(mut self) {
        let s = self.session.take().unwrap();
        let _ = s.finish(Duration::from_secs(2)).await;
    }
}

fn react(emoji: &str, action: ReactionAction) -> MessageAction {
    MessageAction::React {
        emoji: emoji.into(),
        action,
    }
}

#[tokio::test(start_paused = true)]
async fn own_messages_edit_and_delete_and_another_users_edit_is_refused() {
    let server = FakeServer::new();
    server.add_account(TOKEN, ME, "me");
    let mine = server.post(1, ME, "first");
    let theirs = server.post(1, OTHER, "theirs");
    let mut h = Harness::connected(&server).await;
    h.until("history", |h| h.row(theirs).is_some()).await;

    let edit = MessageAction::Edit {
        content: "second".into(),
    };
    assert_eq!(h.act(mine, edit.clone()).await, Ok(ActionOutcome::Done));
    h.until("edited row", |h| {
        h.row(mine)
            .is_some_and(|r| &*r.content == "second" && r.edited_at.is_some())
    })
    .await;
    assert_eq!(
        h.act(theirs, edit).await,
        Ok(ActionOutcome::Refused(Some(WsErrorCode::Forbidden)))
    );
    assert_eq!(server.content(theirs).as_deref(), Some("theirs"));

    assert_eq!(
        h.act(mine, MessageAction::Delete).await,
        Ok(ActionOutcome::Done)
    );
    h.until("row removed", |h| h.row(mine).is_none()).await;
    h.finish().await;
}

#[tokio::test(start_paused = true)]
async fn a_refused_reaction_is_undone_and_a_repeat_add_sends_nothing() {
    let server = FakeServer::new();
    server.add_account(TOKEN, ME, "me");
    let id = server.post(1, OTHER, "react to me");
    let mut h = Harness::connected(&server).await;
    h.until("history", |h| h.row(id).is_some()).await;

    // Accepted: shown, confirmed once, and a second add is not sent.
    let first = h.act(id, react("👍", ReactionAction::Add));
    h.until("optimistic chip", |h| {
        h.chips(id) == vec![("👍".into(), 1, true)]
    })
    .await;
    assert_eq!(first.await, Ok(ActionOutcome::Done));
    assert_eq!(
        h.act(id, react("👍", ReactionAction::Add)).await,
        Ok(ActionOutcome::Done)
    );
    assert_eq!(server.client_frames("reaction_add").len(), 1);
    server.react(id, OTHER, "👍", true);
    h.until("two", |h| h.chips(id) == vec![("👍".into(), 2, true)])
        .await;

    // Refused: the chip goes away again.
    server.script(|s| s.refuse_reactions = true);
    let refused = h.act(id, react("🎉", ReactionAction::Add));
    assert_eq!(
        refused.await,
        Ok(ActionOutcome::Refused(Some(WsErrorCode::ReactionLimit)))
    );
    h.until("undone", |h| h.chips(id) == vec![("👍".into(), 2, true)])
        .await;
    assert_eq!(server.reaction_count(id, "🎉"), 0);
    h.finish().await;
}

#[tokio::test(start_paused = true)]
async fn refused_toggles_leave_the_row_as_the_server_has_it() {
    let server = FakeServer::new();
    server.add_account(TOKEN, ME, "me");
    let id = server.post(1, OTHER, "toggle me");
    let mut h = Harness::connected(&server).await;
    h.until("history", |h| h.row(id).is_some()).await;

    // Add, remove, add, remove, sent at once. The server takes two and
    // refuses the rest: it ends without the reaction, and so must the row.
    server.script(|s| s.reaction_budget = Some(2));
    let outcomes = [
        h.act(id, react("👍", ReactionAction::Add)),
        h.act(id, react("👍", ReactionAction::Remove)),
        h.act(id, react("👍", ReactionAction::Add)),
        h.act(id, react("👍", ReactionAction::Remove)),
    ];
    let mut got = Vec::new();
    for o in outcomes {
        got.push(o.await.unwrap());
    }
    assert_eq!(
        got,
        vec![
            ActionOutcome::Done,
            ActionOutcome::Done,
            ActionOutcome::Refused(Some(WsErrorCode::RateLimited)),
            ActionOutcome::Refused(Some(WsErrorCode::RateLimited)),
        ]
    );
    assert_eq!(server.reaction_count(id, "👍"), 0);
    // The rechecks the refusals started settle it.
    tokio::time::sleep(Duration::from_secs(10)).await;
    h.until("row as the server", |h| h.chips(id).is_empty())
        .await;

    // Another user's reaction meanwhile is kept by the reads too.
    server.script(|s| s.reaction_budget = None);
    server.react(id, OTHER, "👍", true);
    h.until("theirs", |h| h.chips(id) == vec![("👍".into(), 1, false)])
        .await;
    h.finish().await;
}

#[tokio::test(start_paused = true)]
async fn a_pin_shows_on_the_row_and_in_the_pins_list() {
    let server = FakeServer::new();
    server.add_account(TOKEN, ME, "me");
    let id = server.post(1, OTHER, "pin me");
    let mut h = Harness::connected(&server).await;
    h.until("history", |h| h.row(id).is_some()).await;

    let pin = h.act(id, MessageAction::Pin { pinned: true });
    assert_eq!(pin.await, Ok(ActionOutcome::Done));
    h.until("pinned row", |h| h.row(id).is_some_and(|r| r.pinned))
        .await;
    let (reply, rx) = oneshot::channel();
    h.handle
        .command(SessionCommand::LoadPins {
            channel: ch(),
            reply,
        })
        .unwrap();
    let pins = rx.await.unwrap().unwrap();
    assert_eq!(pins.len(), 1);
    assert_eq!(pins[0].server_id().map(MessageId::get), Some(id));
    h.finish().await;
}

#[tokio::test(start_paused = true)]
async fn a_reply_carries_its_parent_and_loses_the_snippet_when_it_is_deleted() {
    let server = FakeServer::new();
    server.add_account(TOKEN, ME, "me");
    let parent = server.post(1, ME, "the plan");
    let mut h = Harness::connected(&server).await;
    h.until("history", |h| h.row(parent).is_some()).await;

    let ticket = h
        .handle
        .send_reply(
            ch(),
            "agreed".to_owned(),
            Some(ReplyTo {
                id: MessageId::new(parent).unwrap(),
                ping: true,
            }),
        )
        .unwrap();
    ticket.result.await.unwrap().unwrap();
    let frame = server.client_frames("chat_send").pop().unwrap();
    assert_eq!(frame["payload"]["reply_to"].as_i64(), Some(parent));
    assert_eq!(frame["payload"]["reply_ping"].as_bool(), Some(true));

    let live = |h: &mut Harness| {
        let groups = h.acc.take_all();
        h.view.apply_all(groups.iter());
        h.view.windows.get(&w()).and_then(|rows| {
            rows.iter()
                .find(|r| r.server_id().is_some_and(|id| id.get() != parent))
                .cloned()
        })
    };
    let mut reply = None;
    h.until("delivered reply", |h| {
        reply = live(h).filter(|r| {
            matches!(
                r.reply.as_ref().and_then(|x| x.snippet.as_ref()),
                Some(ReplySnippet::Live { .. })
            )
        });
        reply.is_some()
    })
    .await;
    let reply_id = reply.unwrap().server_id().unwrap().get();

    assert_eq!(
        h.act(parent, MessageAction::Delete).await,
        Ok(ActionOutcome::Done)
    );
    h.until("redacted snippet", |h| {
        h.row(reply_id).is_some_and(|r| {
            r.reply.as_ref().and_then(|x| x.snippet.clone()) == Some(ReplySnippet::Deleted)
        })
    })
    .await;
    h.finish().await;
}
