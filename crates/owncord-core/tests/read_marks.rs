//! What the reader read and marked unread, and who is typing, from the
//! screen to the server and back: the session passes each of these on.

#![allow(
    clippy::unwrap_used,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]
#![allow(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]

mod common;

use std::time::Duration;

use owncord_core::actions::{ActionOutcome, MessageAction};
use owncord_core::session::WRITER_QUEUE;
use owncord_core::{ForwardAction, RequestDecision, SessionCommand, WindowKey};
use owncord_proto::{ClientMessageId, MessageId, RequestId, SessionId, UserId, WsErrorCode};
use owncord_testserver::FakeServer;
use serde_json::json;
use tokio::sync::oneshot;
use tokio::time::{advance, sleep, timeout};

use common::device::Device;
use common::{Harness, ME, TOKEN, ch};

const OTHER: i64 = 2;
/// The first channel [`FakeServer::populate`] adds.
const FIRST_POPULATED: i64 = 100;

fn msg(id: i64) -> MessageId {
    MessageId::new(id).unwrap()
}

/// A device with channel 1 open and nothing in it.
async fn reader() -> (FakeServer, Harness) {
    reader_on(FakeServer::new()).await
}

async fn reader_on(server: FakeServer) -> (FakeServer, Harness) {
    server.add_account(TOKEN, ME, "me");
    let mut device = Harness::start(&server, TOKEN, ME);
    device.connected().await;
    (server, device)
}

/// Another user posts, and it is shown.
async fn arrives(server: &FakeServer, device: &mut Harness, text: &str) -> i64 {
    let id = server.post(1, OTHER, text);
    let shown = |d: &mut Harness| d.shown().server_ids(WindowKey(ch(1))).last() == Some(&id);
    device.until(text, shown).await;
    id
}

/// The ids of the `mark_read`s the server got, in order.
fn marks(server: &FakeServer) -> Vec<i64> {
    let frames = server.client_frames("mark_read");
    let ids = frames.iter().map(|f| f["payload"]["message_id"].as_i64());
    ids.map(Option::unwrap).collect()
}

fn unread(device: &mut Harness) -> Option<u32> {
    device.shown().unread.get(&ch(1)).map(|u| u.unread)
}

#[tokio::test(start_paused = true)]
async fn what_was_read_just_before_quitting_is_marked() {
    let (server, mut device) = reader().await;
    let first = arrives(&server, &mut device, "first").await;
    device.until("a mark", |_| marks(&server) == [first]).await;
    // The next mark waits for its turn when the app quits.
    let last = arrives(&server, &mut device, "last").await;
    assert_eq!(marks(&server), [first]);
    device.finish().await;
    let told = server.wait_until(|s| marks(s) == [first, last]);
    timeout(Duration::from_secs(5), told).await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn a_mark_the_socket_does_not_take_goes_out_later() {
    let server = FakeServer::new();
    let more = i64::try_from(WRITER_QUEUE).unwrap() + 1;
    server.populate(more, 0);
    let (server, mut device) = reader_on(server).await;
    device.conn().stall_writes(true);
    // One frame is being written and the others fill the queue.
    for i in 0..more {
        let channel = ch(FIRST_POPULATED + i);
        let typing = SessionCommand::Typing { channel };
        device.handle.command(typing).unwrap();
        sleep(Duration::from_millis(1)).await;
    }
    let read = arrives(&server, &mut device, "read meanwhile").await;
    // Longer than a mark waits for its answer before it is written again.
    sleep(Duration::from_secs(8)).await;
    assert!(marks(&server).is_empty());
    device.conn().stall_writes(false);
    device.until("the mark", |_| marks(&server) == [read]).await;
    device.finish().await;
}

#[tokio::test(start_paused = true)]
async fn after_a_refused_mark_unread_the_channel_is_read_again() {
    let (server, mut device) = reader().await;
    let refused = device.act(ch(1), msg(9_999), MessageAction::MarkUnread);
    let refused = refused.await.unwrap();
    let not_found = ActionOutcome::Refused(Some(WsErrorCode::NotFound));
    assert_eq!(refused, not_found);
    let next = arrives(&server, &mut device, "next").await;
    device
        .until("the mark", |d| {
            unread(d) == Some(0) && marks(&server) == [next]
        })
        .await;
    device.finish().await;
}

/// The channel is read on another device while the answer to a Mark Unread
/// here, a refusal, is still on its way.
#[tokio::test(start_paused = true)]
async fn read_elsewhere_while_a_refused_mark_unread_waits() {
    let (server, mut device) = reader().await;
    device.panes.send_modify(|p| p.window_focused = false);
    // Not in the channel, and before what is read there.
    let elsewhere = server.post(2, OTHER, "elsewhere");
    let new = arrives(&server, &mut device, "new").await;
    assert_eq!(unread(&mut device), Some(1));
    device.conn().stall_writes(true);
    let refused = device.act(ch(1), msg(elsewhere), MessageAction::MarkUnread);
    sleep(Duration::from_millis(50)).await;
    let read = json!({"channel_id": 1, "last_read_message_id": new,
                      "unread_count": 0, "mention_count": 0});
    server.broadcast("read_state", read);
    sleep(Duration::from_millis(50)).await;
    device.conn().stall_writes(false);
    let not_found = ActionOutcome::Refused(Some(WsErrorCode::NotFound));
    assert_eq!(refused.await.unwrap(), not_found);
    device
        .until("nothing unread", |d| unread(d) == Some(0))
        .await;
    device.finish().await;
}

#[tokio::test(start_paused = true)]
async fn a_channel_marked_unread_is_read_after_a_visit_to_another_server() {
    let (server, mut device) = reader().await;
    let first = arrives(&server, &mut device, "first").await;
    let last = arrives(&server, &mut device, "last").await;
    device
        .until("a mark", |_| marks(&server).last() == Some(&last))
        .await;
    let before = marks(&server).len();
    let held = device.act(ch(1), msg(first), MessageAction::MarkUnread);
    assert_eq!(held.await.unwrap(), ActionOutcome::Done);
    device.until("the count", |d| unread(d) == Some(2)).await;

    let here = device.panes.borrow().session_id;
    let there = SessionId::new(2);
    assert_ne!(here, there);
    device.panes.send_modify(|p| p.session_id = there);
    sleep(Duration::from_secs(2)).await;
    assert_eq!(unread(&mut device), Some(2), "nobody reads it");
    device.panes.send_modify(|p| {
        p.session_id = here;
        p.visit += 1;
    });
    device
        .until("read again", |d| {
            unread(d) == Some(0) && marks(&server)[before..] == [last]
        })
        .await;
    device.finish().await;
}

#[tokio::test(start_paused = true)]
async fn someone_who_stopped_typing_is_shown_no_more() {
    let (server, mut device) = reader().await;
    let typing = json!({"channel_id": 1, "user_id": OTHER, "username": "other"});
    server.broadcast("typing", typing);
    let who = |d: &mut Harness| d.shown().typing.get(&ch(1)).map(|t| t.to_vec());
    let other = vec![UserId::new(OTHER).unwrap()];
    device
        .until("typing", |d| who(d).as_ref() == Some(&other))
        .await;
    // Moved by hand: the clock does not advance by itself while the session
    // is busy, as it is with an expiry it cannot get past.
    for _ in 0..60 {
        advance(Duration::from_millis(100)).await;
    }
    assert_eq!(who(&mut device), Some(Vec::new()));
    device.finish().await;
}

/// The server reads a channel for whoever writes in it. Only the answer to
/// the message says so when the channel is not open any more.
#[tokio::test(start_paused = true)]
async fn a_channel_written_in_and_left_is_read() {
    let (server, mut device) = reader().await;
    let other = ch(2);
    server.post(2, OTHER, "a question");
    let unread = |d: &mut Harness| d.shown().unread.get(&other).map(|u| u.unread);
    device.until("a badge", |d| unread(d) == Some(1)).await;
    device
        .handle
        .send_message(other, "an answer".into())
        .unwrap();
    device.until("no badge", |d| unread(d) == Some(0)).await;
    device.finish().await;
}

/// The same for a message forwarded there.
#[tokio::test(start_paused = true)]
async fn a_channel_forwarded_to_and_left_is_read() {
    let (server, mut device) = reader().await;
    let other = ch(2);
    let copied = server.post(2, OTHER, "a question");
    let unread = |d: &mut Harness| d.shown().unread.get(&other).map(|u| u.unread);
    device.until("a badge", |d| unread(d) == Some(1)).await;
    let id = ClientMessageId::new(1_800_000_000_000, [1; 16]).unwrap();
    let (reply, done) = oneshot::channel();
    let forward = SessionCommand::Forward {
        request: RequestId::from_random_bytes([2; 16]),
        action: ForwardAction::Copy {
            message: msg(copied),
            to: other,
            id,
        },
        reply,
    };
    device.handle.command(forward).unwrap();
    let sent = |s: &FakeServer| s.client_frames("chat_forward").into_iter().next();
    device.until("the frame", |_| sent(&server).is_some()).await;
    let ok = json!({"type": "chat_forward_ok", "id": sent(&server).unwrap()["id"], "payload":
        {"message_id": copied + 1, "channel_id": 2, "client_message_id": id}});
    server.inject_to(TOKEN, &ok.to_string());
    assert_eq!(done.await.unwrap(), ActionOutcome::Done);
    device.until("no badge", |d| unread(d) == Some(0)).await;
    device.finish().await;
}

/// A message is written in a channel just before the reader opens it. The
/// server tells of it neither live (too early) nor with a hint (the channel
/// is open by then), so the read of the channel is all that says it is new.
#[tokio::test(start_paused = true)]
async fn a_message_just_before_its_channel_opens_in_the_background_is_unread() {
    let server = FakeServer::new();
    server.post(2, OTHER, "long ago");
    let (server, mut device) = reader_on(server).await;
    device.panes.send_modify(|p| p.window_focused = false);
    sleep(Duration::from_secs(5)).await;
    let count = |d: &mut Harness| {
        d.shown()
            .unread
            .get(&ch(2))
            .map(|u| (u.unread, u.last_message))
    };
    let before = count(&mut device).unwrap();
    // The first of these is hinted at once, the second waits for its turn.
    server.post(1, OTHER, "elsewhere");
    let new = server.post(2, OTHER, "just now");
    device.show(ch(2));
    device
        .until("the message", |d| {
            d.shown().server_ids(WindowKey(ch(2))).last() == Some(&new)
        })
        .await;
    sleep(Duration::from_secs(5)).await;
    let after = Some((before.0 + 1, Some(msg(new))));
    assert_eq!(count(&mut device), after);
    device.show(ch(1));
    sleep(Duration::from_secs(5)).await;
    assert_eq!(count(&mut device), after, "also once it is left");
    // Back and read: nothing is left.
    device.panes.send_modify(|p| p.window_focused = true);
    device.show(ch(2));
    device
        .until("the mark", |d| {
            count(d) == Some((0, Some(msg(new)))) && marks(&server).contains(&new)
        })
        .await;
    device.finish().await;
}

/// Edge case: a DM opens on a server that keeps its first message out of the
/// frame, that message is marked unread on another device, and the read of
/// the main pane lands after that. Every message of a DM is told, so the read
/// brings none the counters lack.
#[tokio::test(start_paused = true)]
async fn a_dm_in_the_main_pane_counts_a_message_marked_unread_elsewhere_once() {
    let (server, mut device) = reader().await;
    server.add_account("elsewhere", ME, "me");
    let elsewhere = server.virtual_device("elsewhere");
    let request = server.add_dm_request(ME, OTHER, "first");
    server.decide_request_elsewhere(ME, request, RequestDecision::Accept);
    let dm = server.dm_request_channel(request).unwrap();
    let first = server.message_ids(dm)[0];
    elsewhere.send(
        "mark_unread",
        json!({"channel_id": dm, "message_id": first}),
    );
    // Not at its end, so nothing is read.
    (device.panes).send_modify(|p| (p.main_channel, p.main_at_bottom) = (Some(ch(dm)), false));
    sleep(Duration::from_secs(20)).await;
    let mut unread = || device.shown().unread.get(&ch(dm)).map(|u| u.unread);
    assert_eq!(unread(), Some(1));
    server.post(dm, OTHER, "second");
    sleep(Duration::from_secs(1)).await;
    assert_eq!(unread(), Some(2));
    device.finish().await;
}
