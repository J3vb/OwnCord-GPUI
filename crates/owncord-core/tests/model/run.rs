//! Takes the steps of a run.

use owncord_core::actions::MessageAction;
use owncord_core::threads::ThreadAction;
use owncord_core::{PollAction, ReplyTo, SessionCommand, WindowKey, new_request_id};
use owncord_proto::RequestId;
use owncord_proto::payloads::ReactionAction;
use tokio::sync::oneshot;
use tokio::time::{Duration, Instant, sleep};

use crate::client::{Client, chan, msg};
use crate::steps::{Act, Change, Net, Parts, Step, View};
use crate::world::{DM, Kind, ME, Msg, Poll, TEXT, World};

const EMOJI: [&str; 3] = ["a", "b", "c"];

pub async fn run(c: &mut Client, p: Parts, step: Step) {
    c.server.lock().timers(Instant::now());
    match step {
        Step::Change(change) => {
            if let Some(ch) = conversation(c, p, change) {
                others(c, p, ch, change).await;
            }
        }
        Step::Net(net) => network(c, net).await,
        Step::View(view) => look(c, view),
        Step::Act(act) => {
            // Sending ends a Mark Unread: which came first has to be clear.
            if p.reading && matches!(act, Act::Send { .. } | Act::Unread { .. }) {
                c.catch_up().await;
            }
            mine(c, act).await;
        }
    }
    c.settle().await;
}

fn pick<T: Copy>(from: &[T], n: u8) -> Option<T> {
    from.get(usize::from(n).checked_rem(from.len())?).copied()
}

fn user(n: u8) -> i64 {
    [2, 3, ME][usize::from(n) % 3]
}

fn key(ch: i64) -> WindowKey {
    WindowKey(chan(ch))
}

fn request<T>() -> (RequestId, oneshot::Sender<T>) {
    (new_request_id(), oneshot::channel().0)
}

/// Message `n` of `ch`, counted from the newest.
fn message(w: &World, ch: i64, n: u8) -> Option<i64> {
    let ids: Vec<i64> = w.channels.get(&ch)?.msgs.keys().rev().copied().collect();
    pick(&ids, n)
}

/// A poll of `ch`.
fn poll(w: &World, ch: i64, n: u8) -> Option<i64> {
    let polls = w.channels.get(&ch)?.msgs.iter().rev();
    let ids: Vec<i64> = polls
        .filter(|(_, m)| m.poll.is_some())
        .map(|(id, _)| *id)
        .collect();
    pick(&ids, n)
}

fn thread(c: &Client, n: u8) -> Option<i64> {
    let all: Vec<i64> = c.server.lock().world.threads().map(|(id, _)| id).collect();
    pick(&all, n)
}

/// The conversation a change is in; for the end of a thread, the thread.
fn conversation(c: &Client, p: Parts, change: Change) -> Option<i64> {
    let at = match change {
        Change::EndThread { which } => return thread(c, which),
        Change::Post { at, .. }
        | Change::PostMany { at, .. }
        | Change::Reply { at, .. }
        | Change::Ask { at }
        | Change::Edit { at, .. }
        | Change::Delete { at, .. }
        | Change::React { at, .. }
        | Change::Pin { at, .. }
        | Change::Vote { at, .. }
        | Change::EndPoll { at, .. }
        | Change::StartThread { at, .. }
        | Change::ReadElsewhere { at } => at,
    };
    let s = c.server.lock();
    let reached = |id: &i64| p.channels || *id != TEXT[1] && *id != DM;
    let all: Vec<i64> = s.world.channels.keys().copied().filter(reached).collect();
    pick(&all, at)
}

/// Gets message `id` ready to change, unless it goes on the way there.
async fn ready(c: &mut Client, ch: i64, id: Option<i64>) -> Option<i64> {
    c.touch(ch, id?).await;
    id.filter(|id| c.server.lock().world.find(*id).is_some())
}

async fn others(c: &mut Client, p: Parts, ch: i64, change: Change) {
    let server = c.server.clone();
    let nth = |n: u8| message(&server.lock().world, ch, n);
    match change {
        Change::Post { by, mention, .. } => {
            let msg = Msg {
                text: format!("said by {}", user(by)),
                mention: mention && user(by) != ME,
                ..Msg::default()
            };
            post(c, p, ch, user(by), msg).await;
        }
        Change::PostMany { n, .. } => {
            for i in 0..c.room(ch, n.into()).await {
                let msg = Msg {
                    author: 2 + (i % 2) as i64,
                    text: format!("many {i}"),
                    ..Msg::default()
                };
                server.lock().post(ch, msg, None);
            }
        }
        Change::Reply { by, to, .. } => {
            let msg = Msg {
                text: "an answer".to_owned(),
                reply_to: nth(to),
                ..Msg::default()
            };
            post(c, p, ch, user(by), msg).await;
        }
        Change::Ask { .. } => {
            let msg = Msg {
                text: "poll".to_owned(),
                poll: Some(Poll::default()),
                ..Msg::default()
            };
            post(c, p, ch, 3, msg).await;
        }
        Change::Delete { which, n, .. } => {
            let mut ids: Vec<i64> = (0..n).filter_map(|i| nth(which.wrapping_add(i))).collect();
            ids.dedup();
            if let Some(oldest) = ids.iter().min() {
                c.touch(ch, *oldest).await;
                server.lock().delete(ch, &ids, 3, n > 1);
            }
        }
        Change::Vote {
            which, by, answer, ..
        } => {
            let id = poll(&server.lock().world, ch, which);
            if let Some(id) = ready(c, ch, id).await {
                server.lock().vote(id, user(by), Some(answer.into()));
            }
        }
        Change::EndPoll { which, .. } => {
            let id = poll(&server.lock().world, ch, which);
            if let Some(id) = ready(c, ch, id).await {
                server.lock().vote(id, 3, None);
            }
        }
        Change::EndThread { .. } => {
            let starter = server.lock().world.starter(ch);
            if let Some((parent, starter)) = starter {
                c.touch(parent, starter).await;
                server.lock().end_thread(ch);
            }
        }
        Change::ReadElsewhere { .. } => {
            let mut s = server.lock();
            let last = s.world.channels[&ch].last();
            s.mark_read(ch, last);
        }
        Change::Edit { which, .. }
        | Change::React { which, .. }
        | Change::Pin { which, .. }
        | Change::StartThread { which, .. } => {
            if let Some(id) = ready(c, ch, nth(which)).await {
                alter(c, ch, id, change);
            }
        }
    }
}

/// `by` posts `msg`.
async fn post(c: &mut Client, p: Parts, ch: i64, by: i64, msg: Msg) {
    c.room(ch, 1).await;
    if p.reading && by == ME {
        // Sending ends a Mark Unread: which came first has to be clear.
        c.catch_up().await;
    }
    c.server.lock().post(ch, Msg { author: by, ..msg }, None);
}

/// Changes message `id` of `ch`.
fn alter(c: &Client, ch: i64, id: i64, change: Change) {
    let mut s = c.server.lock();
    match change {
        Change::Edit { .. } => {
            let text = format!("edited {:?}", s.world.edit_time());
            s.edit(id, &text);
        }
        Change::React { by, emoji, add, .. } => {
            s.react(id, user(by), EMOJI[usize::from(emoji) % 3], add);
        }
        Change::Pin { pinned, .. } => s.pin(id, 3, pinned),
        Change::StartThread { .. } => {
            let bare = s.world.msg(id).is_some_and(|(_, m)| m.thread.is_none());
            if bare && s.world.channels[&ch].kind == Kind::Text {
                let made = s.world.start_thread(id, "thread", 3);
                s.thread_moved(made.unwrap());
            }
        }
        _ => {}
    }
}

async fn network(c: &mut Client, net: Net) {
    let server = c.server.clone();
    match net {
        Net::Swap => server.lock().swap(),
        Net::Dispatch(n) => server.lock().dispatch(n.into()),
        Net::Pump(n) => server.lock().pump(n.into()),
        Net::Deliver(n) => server.lock().deliver(n.into()),
        Net::Read(n) => server.lock().read(n.into()),
        Net::Flow => {
            server.lock().flow();
        }
        Net::Serve(n) | Net::Answer(n) | Net::Fail(n) => {
            let mut s = server.lock();
            if let Some(i) = usize::from(n).checked_rem(s.calls.len()) {
                match net {
                    Net::Serve(_) => s.serve(i),
                    _ => s.answer(i, matches!(net, Net::Fail(_))),
                }
            }
        }
        Net::Hints => server.lock().send_hints(),
        Net::CountMentions => server.lock().count_all_mentions(),
        Net::Threads => server.lock().send_threads(),
        Net::Cut { read } => {
            let mut s = server.lock();
            if read {
                s.read(usize::MAX);
            }
            s.cut();
        }
        Net::Forget => server.lock().forget = true,
        Net::Wait(ms) => {
            // A socket is quick next to what the client waits for.
            c.catch_up().await;
            for _ in 0..ms.div_ceil(500) {
                sleep(Duration::from_millis(ms.min(500).into())).await;
                let mut s = server.lock();
                s.timers(Instant::now());
                s.flow();
            }
        }
        Net::Draw => c.draw(),
    }
}

fn look(c: &Client, view: View) {
    let open = |w: u8| pick(&c.open(), w).unwrap();
    match view {
        View::Main(n) => {
            let to = pick(&TEXT, n).map(chan);
            c.panes.send_modify(|p| {
                if p.main_channel != to {
                    p.thread = None;
                    p.main_at_bottom = false;
                }
                p.main_channel = to;
            });
        }
        View::Thread(n) => {
            let to = n.and_then(|n| thread(c, n)).map(chan);
            c.panes.send_modify(|p| {
                p.thread_at_bottom &= p.thread == to;
                p.thread = to;
            });
        }
        View::Dm(on) => {
            let to = on.then_some(chan(DM));
            c.panes.send_modify(|p| {
                p.dm_at_bottom &= p.open_dm == to;
                p.open_dm = to;
            });
        }
        View::Look { focused } => c.panes.send_modify(|p| p.window_focused = focused),
        View::Bottom { main, dm, thread } => c.panes.send_modify(|p| {
            p.main_at_bottom = main;
            p.dm_at_bottom = dm;
            p.thread_at_bottom = thread;
        }),
        View::Older { w } => c.command(SessionCommand::LoadOlder {
            window: key(open(w)),
        }),
        View::Newer { w } => c.command(SessionCommand::LoadNewer {
            window: key(open(w)),
        }),
        View::Release { w } => c.command(SessionCommand::ReleaseHistory {
            window: key(open(w)),
        }),
        View::Present { w } => c.command(SessionCommand::JumpToPresent {
            window: key(open(w)),
        }),
        View::Jump { w, which } => {
            let id = message(&c.server.lock().world, open(w), which);
            if let Some(id) = id {
                let (window, message) = (key(open(w)), msg(id));
                c.command(SessionCommand::JumpToMessage { window, message });
            }
        }
        View::Seen { w, which } => {
            if let Some((ch, id)) = shown(c, w, which) {
                let (channel, message) = (chan(ch), msg(id));
                c.command(SessionCommand::Seen { channel, message });
            }
        }
    }
}

/// Row `which` of an open window and its channel.
fn shown(c: &Client, w: u8, which: u8) -> Option<(i64, i64)> {
    let ch = pick(&c.open(), w)?;
    let ids: Vec<i64> = c.ids(ch).into_iter().rev().collect();
    Some((ch, pick(&ids, which)?))
}

/// The viewer acts on row `which`.
fn act(c: &Client, w: u8, which: u8, action: MessageAction) {
    if let Some((ch, id)) = shown(c, w, which) {
        let (request, reply) = request();
        let (channel, message) = (chan(ch), msg(id));
        c.command(SessionCommand::Act {
            request,
            channel,
            message,
            action,
            reply,
        });
    }
}

fn thread_act(c: &Client, action: ThreadAction) {
    let (request, reply) = request();
    c.command(SessionCommand::ThreadAct {
        request,
        action,
        reply,
    });
}

/// A thread the client knows.
fn known(c: &Client, n: u8) -> Option<i64> {
    let all: Vec<i64> = c.view.threads.iter().map(|t| t.id.get()).collect();
    pick(&all, n)
}

async fn mine(c: &mut Client, what: Act) {
    match what {
        Act::Send { w, reply } => send(c, w, reply).await,
        Act::Again => {
            if let Some(id) = c.failed().first().copied() {
                let reply = oneshot::channel().0;
                c.command(SessionCommand::Retry { id, reply });
            }
        }
        Act::Discard => {
            if let Some(id) = c.failed().first().copied() {
                c.command(SessionCommand::Discard { id });
                c.sent.retain(|s| *s != id);
            }
        }
        Act::Edit { w, which } => {
            if shown(c, w, which).is_some_and(|(ch, id)| c.is_mine(ch, id)) {
                let content = format!("mine, edited {which}");
                act(c, w, which, MessageAction::Edit { content });
            }
        }
        Act::Delete { w, which } => act(c, w, which, MessageAction::Delete),
        Act::React {
            w,
            which,
            emoji,
            add,
        } => {
            let emoji = EMOJI[usize::from(emoji) % 3].to_owned();
            let action = if add {
                ReactionAction::Add
            } else {
                ReactionAction::Remove
            };
            act(c, w, which, MessageAction::React { emoji, action });
        }
        Act::Pin { w, which, pinned } => act(c, w, which, MessageAction::Pin { pinned }),
        Act::Unread { w, which } => act(c, w, which, MessageAction::MarkUnread),
        Act::Vote { w, which, answer } => vote(c, w, which, answer),
        Act::MarkRead { at } => {
            // The badge of a mention comes before the hint of its message:
            // the mark goes after both.
            c.server.lock().send_hints();
            c.catch_up().await;
            let all: Vec<_> = c.view.unread.keys().copied().collect();
            if let Some(ch) = pick(&all, at) {
                c.command(SessionCommand::MarkRead { channels: vec![ch] });
            }
        }
        Act::Thread { .. } | Act::EndThread { .. } | Act::Follow { .. } => my_thread(c, what),
    }
}

fn my_thread(c: &Client, what: Act) {
    match what {
        Act::Thread { which } => {
            // The first open window is the main pane's.
            if let Some((ch, id)) = shown(c, 0, which) {
                thread_act(
                    c,
                    ThreadAction::Create {
                        channel: chan(ch),
                        message: msg(id),
                        name: "mine".to_owned(),
                        auto_archive_minutes: None,
                    },
                );
            }
        }
        Act::EndThread { which } => {
            if let Some(thread) = known(c, which).map(chan) {
                thread_act(c, ThreadAction::Delete { thread });
            }
        }
        Act::Follow { which, on } => {
            if let Some(thread) = known(c, which).map(chan) {
                thread_act(c, ThreadAction::Follow { thread, follow: on });
            }
        }
        _ => {}
    }
}

async fn send(c: &mut Client, w: u8, reply: Option<u8>) {
    let ch = pick(&c.open(), w).unwrap();
    c.room(ch, 1).await;
    let to = reply.and_then(|n| shown(c, w, n));
    let to = to.map(|(_, id)| ReplyTo {
        id: msg(id),
        ping: false,
    });
    let text = format!("mine {}", c.sent.len());
    let ticket = c.handle.send_reply(chan(ch), text, to).unwrap();
    c.settle().await;
    if let Ok(id) = ticket.result.await.unwrap() {
        c.sent.push(id);
    }
}

fn vote(c: &Client, w: u8, which: u8, answer: u8) {
    let ch = pick(&c.open(), w).unwrap();
    let id = poll(&c.server.lock().world, ch, which);
    if let Some(id) = id.filter(|id| c.ids(ch).contains(id)) {
        let answers = (answer != 0).then_some(i64::from(answer));
        let action = PollAction::Vote {
            message: msg(id),
            answers: answers.into_iter().collect(),
        };
        let (request, reply) = request();
        c.command(SessionCommand::PollAct {
            request,
            action,
            reply,
        });
    }
}
