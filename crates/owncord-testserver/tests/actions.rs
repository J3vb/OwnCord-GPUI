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
use owncord_core::threads::{ThreadAction, ThreadRow};
use owncord_core::{
    ConnectionState, DeltaView, JumpLanding, MessageRow, ReplySnippet, ReplyTo, ServerSession,
    SessionCommand, SessionConfig, SessionHandle, SessionParams, SharedAccumulator, ThreadQuery,
    VisiblePanes, WindowKey, new_request_id,
};
use owncord_proto::payloads::ReactionAction;
use owncord_proto::{ChannelId, MessageId, SessionId, WsErrorCode};
use owncord_testserver::{FakeServer, ManualClock, MemConnector};
use secrecy::SecretString;
use serde_json::json;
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
    panes: watch::Sender<VisiblePanes>,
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
            privacy_source: server.privacy(),
            channels_source: server.channel_routes(),
            warm: None,
            unsent: None,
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
            panes,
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

    fn unread(&mut self) -> Option<(u32, Option<MessageId>)> {
        let groups = self.acc.take_all();
        self.view.apply_all(groups.iter());
        let row = self.view.unread.get(&ch())?;
        Some((row.unread, row.last_read))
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

/// Marked unread while it is on screen at the bottom, the channel keeps its
/// count; a refused mark leaves it read.
#[tokio::test(start_paused = true)]
async fn mark_unread_brings_the_count_back_and_a_refusal_does_not() {
    let server = FakeServer::new();
    server.add_account(TOKEN, ME, "me");
    let first = server.post(1, OTHER, "one");
    let second = server.post(1, OTHER, "two");
    server.post(1, OTHER, "three");
    let mut h = Harness::connected(&server).await;
    h.until("history", |h| h.row(second).is_some()).await;
    assert_eq!(
        h.act(second + 100, MessageAction::MarkUnread).await,
        Ok(ActionOutcome::Refused(Some(WsErrorCode::NotFound)))
    );
    assert_eq!(h.unread().map(|(n, _)| n), Some(0));
    assert_eq!(
        h.act(second, MessageAction::MarkUnread).await,
        Ok(ActionOutcome::Done)
    );
    h.until("unread", |h| h.unread() == Some((2, MessageId::new(first))))
        .await;
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert_eq!(h.unread(), Some((2, MessageId::new(first))));
    h.finish().await;
}

/// One message is read on its own; one that is gone is no error.
#[tokio::test(start_paused = true)]
async fn a_message_is_read_alone() {
    let server = FakeServer::new();
    server.add_account(TOKEN, ME, "me");
    let id = server.post(1, OTHER, "start here");
    server.post(1, OTHER, "later");
    let h = Harness::connected(&server).await;
    let read = async |id: i64| {
        let (reply, rx) = oneshot::channel();
        let (channel, message) = (ch(), MessageId::new(id).unwrap());
        h.handle
            .command(SessionCommand::LoadMessage {
                channel,
                message,
                reply,
            })
            .unwrap();
        rx.await.unwrap().unwrap()
    };
    assert_eq!(&*read(id).await.unwrap().content, "start here");
    assert!(read(id + 100).await.is_none());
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

/// The server stores a reaction before it tells of it: a read in between
/// has it already, and its frame must not count it again.
#[tokio::test(start_paused = true)]
async fn a_reaction_read_just_before_its_frame_counts_once() {
    let server = FakeServer::new();
    server.add_account(TOKEN, ME, "me");
    let id = server.post(1, OTHER, "hello");
    for i in 0..100 {
        server.post(1, OTHER, &format!("m{i}"));
    }
    server.react(id, OTHER, "👍", true);
    let mut h = Harness::connected(&server).await;
    // Past the second read of a channel just opened.
    tokio::time::sleep(Duration::from_secs(5)).await;
    h.handle
        .command(SessionCommand::LoadOlder { window: w() })
        .unwrap();
    let once = vec![("👍".to_owned(), 1, false)];
    h.until("the older page", |h| h.chips(id) == once).await;
    let late = json!({"message_id": id, "channel_id": 1, "emoji": "👍",
                      "user_id": OTHER, "action": "add"});
    server.broadcast("reaction_update", late);
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert_eq!(h.chips(id), once);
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
async fn the_reaction_users_read_names_who_reacted_with_that_emoji() {
    let server = FakeServer::new();
    server.add_account(TOKEN, ME, "me");
    let id = server.post(1, OTHER, "vote");
    server.react(id, OTHER, "👍", true);
    server.react(id, ME, "👍", true);
    server.react(id, OTHER, "🎉", true);
    let h = Harness::connected(&server).await;

    let read = |emoji: &str| {
        let (reply, rx) = oneshot::channel();
        h.handle
            .command(SessionCommand::LoadReactionUsers {
                channel: ch(),
                message: MessageId::new(id).unwrap(),
                emoji: emoji.to_owned(),
                reply,
            })
            .unwrap();
        rx
    };
    let thumbs = read("👍").await.unwrap().unwrap();
    let mut ids: Vec<i64> = thumbs.iter().map(|u| u.id.get()).collect();
    ids.sort_unstable();
    let mut want = vec![ME, OTHER];
    want.sort_unstable();
    assert_eq!(ids, want);
    let party = read("🎉").await.unwrap().unwrap();
    assert_eq!(party.len(), 1);
    assert_eq!(party[0].username, format!("user{OTHER}"));
    assert!(read("🙃").await.unwrap().unwrap().is_empty());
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

fn thread_act(h: &Harness, action: ThreadAction) -> oneshot::Receiver<ActionOutcome> {
    let (reply, rx) = oneshot::channel();
    h.handle
        .command(SessionCommand::ThreadAct {
            request: new_request_id(),
            action,
            reply,
        })
        .unwrap();
    rx
}

fn known_thread(h: &mut Harness, id: i64) -> Option<Arc<ThreadRow>> {
    let groups = h.acc.take_all();
    h.view.apply_all(groups.iter());
    h.view.threads.iter().find(|t| t.id.get() == id).cloned()
}

/// The thread beside the channel was deleted while the connection was away
/// too long for a replay: the server refuses to follow it, and it goes.
#[tokio::test(start_paused = true)]
async fn a_thread_deleted_during_a_long_drop_goes_when_its_focus_is_refused() {
    let server = FakeServer::new();
    server.add_account(TOKEN, ME, "me");
    let starter = server.post(1, OTHER, "plan this");
    let thread = server.add_thread(starter, OTHER, "plan");
    let mut h = Harness::connected(&server).await;
    h.until("thread", |h| known_thread(h, thread).is_some())
        .await;
    h.panes
        .send_modify(|p| p.thread = Some(ChannelId::new(thread).unwrap()));
    h.until("focus", |_| {
        !server.client_frames("thread_focus").is_empty()
    })
    .await;
    let refuse = |code: &str| {
        let sent = server.client_frames("thread_focus");
        let error = serde_json::json!({"type": "error", "id": sent[0]["id"],
            "payload": {"code": code, "message": "no"}});
        server.inject(&error.to_string());
    };
    refuse("INTERNAL_ERROR");
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert!(known_thread(&mut h, thread).is_some());
    server.forget_thread(thread);
    refuse("NOT_FOUND");
    h.until("gone", |h| known_thread(h, thread).is_none()).await;
}

#[tokio::test(start_paused = true)]
async fn a_thread_is_created_followed_changed_and_deleted_on_its_starter() {
    let server = FakeServer::new();
    server.add_account(TOKEN, ME, "me");
    let starter = server.post(1, OTHER, "plan this");
    let taken = server.post(1, OTHER, "already discussed");
    let theirs = server.add_thread(taken, OTHER, "older talk");
    let mut h = Harness::connected(&server).await;
    h.until("history", |h| h.row(taken).is_some()).await;
    // The starter's thread arrives with history.
    h.until("thread from history", |h| known_thread(h, theirs).is_some())
        .await;
    assert_eq!(
        h.row(taken).unwrap().thread.map(ChannelId::get),
        Some(theirs)
    );

    let create = |name: &str, message: i64| ThreadAction::Create {
        channel: ch(),
        message: MessageId::new(message).unwrap(),
        name: name.to_owned(),
        auto_archive_minutes: None,
    };
    assert_eq!(
        thread_act(&h, create("   ", starter)).await,
        Ok(ActionOutcome::NotSent),
        "a blank name is not sent"
    );
    assert_eq!(
        thread_act(&h, create("Release plan", starter)).await,
        Ok(ActionOutcome::Done)
    );
    let mut tid = 0;
    h.until("starter linked", |h| {
        tid = h
            .row(starter)
            .and_then(|r| r.thread)
            .map_or(0, ChannelId::get);
        tid != 0
    })
    .await;
    let t = known_thread(&mut h, tid).unwrap();
    assert_eq!(&*t.name, "Release plan");
    assert_eq!(t.following, Some(true));

    // Someone else's thread on that message: refused, and that thread is
    // read so the caller can open it.
    assert_eq!(
        thread_act(&h, create("Mine", taken)).await,
        Ok(ActionOutcome::Refused(Some(WsErrorCode::ThreadExists)))
    );

    let thread = ChannelId::new(tid).unwrap();
    assert_eq!(
        thread_act(
            &h,
            ThreadAction::Follow {
                thread,
                follow: false
            }
        )
        .await,
        Ok(ActionOutcome::Done)
    );
    assert!(!server.follows(ME, tid));
    h.until("unfollowed", |h| {
        known_thread(h, tid).is_some_and(|t| t.following == Some(false))
    })
    .await;
    assert_eq!(
        thread_act(
            &h,
            ThreadAction::Update {
                thread,
                name: None,
                archived: Some(true),
                locked: None,
                auto_archive_minutes: None,
                tags: None,
            }
        )
        .await,
        Ok(ActionOutcome::Done)
    );
    h.until("archived", |h| {
        known_thread(h, tid).is_some_and(|t| t.archived && t.following == Some(false))
    })
    .await;

    // The list route finds it among the archived ones.
    let (reply, rx) = oneshot::channel();
    h.handle
        .command(SessionCommand::LoadThreads {
            channel: ch(),
            query: ThreadQuery {
                archived: true,
                ..ThreadQuery::default()
            },
            reply,
        })
        .unwrap();
    let page = rx.await.unwrap().unwrap();
    assert_eq!(page.threads.len(), 1);
    assert_eq!(page.threads[0].id, thread);

    // Read alone it is known; one that is not there is gone.
    let read = async |thread: ChannelId| {
        let (reply, rx) = oneshot::channel();
        h.handle
            .command(SessionCommand::LoadThread { thread, reply })
            .unwrap();
        rx.await.unwrap()
    };
    assert_eq!(read(thread).await, JumpLanding::Found);
    let other = ChannelId::new(tid + 100).unwrap();
    assert_eq!(read(other).await, JumpLanding::Gone);

    assert_eq!(
        thread_act(&h, ThreadAction::Delete { thread }).await,
        Ok(ActionOutcome::Done)
    );
    h.until("gone and unlinked", |h| {
        known_thread(h, tid).is_none() && h.row(starter).is_some_and(|r| r.thread.is_none())
    })
    .await;
    h.finish().await;
}

fn pin(h: &Harness, channel: i64, pinned: bool) -> oneshot::Receiver<ActionOutcome> {
    let (reply, rx) = oneshot::channel();
    h.handle
        .command(SessionCommand::SetSidebarPin {
            request: new_request_id(),
            channel: ChannelId::new(channel).unwrap(),
            pinned,
            reply,
        })
        .unwrap();
    rx
}

fn pinned(h: &mut Harness) -> Vec<i64> {
    let groups = h.acc.take_all();
    h.view.apply_all(groups.iter());
    h.view.sidebar_pins.iter().map(|c| c.get()).collect()
}

#[tokio::test(start_paused = true)]
async fn a_sidebar_pin_is_added_removed_and_refused() {
    let server = FakeServer::new();
    server.add_account(TOKEN, ME, "me");
    server.keep_sidebar_pins(ME, &[2]);
    let mut h = Harness::connected(&server).await;
    h.until("the list of ready", |h| pinned(h) == [2]).await;
    assert!(h.view.policies.as_ref().unwrap().sidebar_pins);

    assert_eq!(pin(&h, 1, true).await, Ok(ActionOutcome::Done));
    assert_eq!(pinned(&mut h), [2, 1], "the newest pin is last");
    assert_eq!(
        pin(&h, 1, true).await,
        Ok(ActionOutcome::Done),
        "a repeat changes nothing"
    );
    assert_eq!(pinned(&mut h), [2, 1]);
    assert_eq!(pin(&h, 2, false).await, Ok(ActionOutcome::Done));
    assert_eq!(pinned(&mut h), [1]);
    assert_eq!(
        pin(&h, 99, true).await,
        Ok(ActionOutcome::Refused(Some(WsErrorCode::NotFound)))
    );
    assert_eq!(pinned(&mut h), [1], "a refusal changes nothing");
    h.finish().await;
}

#[tokio::test(start_paused = true)]
async fn a_pin_whose_answer_is_lost_shows_after_the_reconnect() {
    let server = FakeServer::new();
    server.add_account(TOKEN, ME, "me");
    server.keep_sidebar_pins(ME, &[]);
    let mut h = Harness::connected(&server).await;
    server.lose_next_pin_answer();
    assert_eq!(pin(&h, 2, true).await, Ok(ActionOutcome::Unconfirmed));
    h.until("the server's list", |h| pinned(h) == [2]).await;
    h.finish().await;
}
