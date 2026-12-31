//! Runs a session against a small model of the server: random events, steps
//! of the viewer and network troubles, in every order the server allows.
//! Once everything arrived, what the client shows must be what is true.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]
#![allow(
    clippy::disallowed_methods,
    reason = "G-070: a paused runtime of its own for every run; tests only"
)]

mod check;
mod client;
mod run;
mod server;
mod steps;
mod world;

use std::sync::Arc;

use owncord_core::{HistoryEdge, MessageRow, SessionCommand, WindowKey};
use proptest::prelude::*;
use proptest::test_runner::{Config, TestCaseError};

use client::{Client, Shared, chan};
use run::run;
use server::Server;
use steps::{Act, Change, Net, Parts, Step, View, parts, steps};
use world::Msg;

/// Compares what is on screen with what is true. With `present` every
/// window must reach its newest message.
async fn all(c: &mut Client, present: bool) -> Result<(), String> {
    c.draw();
    check::merged(c)?;
    let s = c.server.lock();
    for ch in c.open() {
        check::window(c, &s.world, ch, present)?;
    }
    check::outbox(c, &s.receipts)?;
    check::threads(c, &s.world, &s.silent)?;
    check::marked(c, &s.world, &(&s.silent | &s.untold))
}

/// Every open window loads its older pages, up to the first message.
async fn to_the_start(c: &mut Client) {
    for _ in 0..200 {
        let more = c.open().into_iter().find(|ch| {
            let w = WindowKey(chan(*ch));
            let known = c.server.lock().world.channels.contains_key(ch);
            known
                && c.view
                    .history
                    .get(&w)
                    .is_none_or(|(older, _)| *older != HistoryEdge::End)
        });
        let Some(ch) = more else { break };
        c.command(SessionCommand::LoadOlder {
            window: WindowKey(chan(ch)),
        });
        c.settle().await;
        c.server.lock().answer_all();
        c.settle().await;
    }
}

async fn play(p: Parts, before: usize, script: &[Step]) -> Result<(), String> {
    let server = Shared::default();
    *server.lock() = Server::new();
    for i in 0..before {
        let msg = Msg {
            author: 2 + (i % 2) as i64,
            text: format!("before {i}"),
            ..Msg::default()
        };
        server.lock().world.post(1, msg);
    }
    let mut c = Client::start(server);
    c.settle().await;
    for step in script {
        run(&mut c, p, *step).await;
    }
    c.quiet().await;
    all(&mut c, false)
        .await
        .map_err(|e| format!("stage 1: {e}"))?;
    // The windows as the state holds them, but for the place of an echo.
    let shown = c.view.windows.clone();
    c.panes.send_modify(|p| p.visit += 1);
    c.settle().await;
    for ch in c.open() {
        let stored = |v: Option<&Vec<Arc<MessageRow>>>| {
            let rows = v.into_iter().flatten().filter(|r| r.server_id().is_some());
            rows.cloned().collect::<Vec<_>>()
        };
        let w = WindowKey(chan(ch));
        let (a, b) = (stored(shown.get(&w)), stored(c.view.windows.get(&w)));
        check::same(&a, &b).map_err(|e| format!("{ch}, state: {e}"))?;
    }
    c.quiet().await;
    all(&mut c, false)
        .await
        .map_err(|e| format!("stage 2: {e}"))?;
    // Back to the present and up to the first message.
    for ch in c.open() {
        c.command(SessionCommand::JumpToPresent {
            window: WindowKey(chan(ch)),
        });
    }
    c.quiet().await;
    all(&mut c, true)
        .await
        .map_err(|e| format!("present: {e}"))?;
    to_the_start(&mut c).await;
    all(&mut c, false)
        .await
        .map_err(|e| format!("stage 3: {e}"))?;
    // A connection that starts afresh.
    {
        let mut s = c.server.lock();
        s.forget = true;
        s.cut();
    }
    c.quiet().await;
    all(&mut c, false)
        .await
        .map_err(|e| format!("stage 4: {e}"))?;
    {
        let s = c.server.lock();
        check::unread(&c, &s.world, &s.silent)?;
    }
    c.end().await;
    Ok(())
}

fn check(p: Parts, before: usize, script: &[Step]) -> Result<(), TestCaseError> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .start_paused(true)
        .build()
        .unwrap();
    rt.block_on(play(p, before, script))
        .map_err(TestCaseError::fail)
}

/// `PROPTEST_CASES` runs more of them.
fn config() -> Config {
    let cases = std::env::var("PROPTEST_CASES").ok();
    Config {
        cases: cases.and_then(|n| n.parse().ok()).unwrap_or(128),
        failure_persistence: None,
        max_shrink_iters: 4000,
        ..Config::default()
    }
}

proptest! {
    #![proptest_config(config())]

    /// One channel, one connection.
    #[test]
    fn one_channel(before in 0..20_usize, script in steps(Parts::default(), 40)) {
        check(Parts::default(), before, &script)?;
    }

    /// Any of the parts together.
    #[test]
    fn any_parts(
        before in 0..20_usize,
        (p, script) in parts().prop_flat_map(|p| (Just(p), steps(p, 60))),
    ) {
        check(p, before, &script)?;
    }
}

/// Somebody mentions the viewer in a thread they do not follow, which they
/// close as the message comes: the follow and the total come after it.
#[test]
fn a_mention_that_starts_a_follow_marks_the_closed_thread() {
    let p = Parts {
        threads: true,
        ..Parts::default()
    };
    let post = |at, by, mention| Step::Change(Change::Post { at, by, mention });
    let script = [
        post(0, 0, false),
        Step::Change(Change::StartThread { at: 0, which: 0 }),
        Step::Net(Net::Flow),
        Step::Net(Net::Read(1)),
        Step::View(View::Thread(Some(0))),
        Step::Net(Net::Read(1)),
        post(1, 21, true),
        Step::Net(Net::Swap),
        Step::Net(Net::Threads),
        Step::View(View::Thread(None)),
    ];
    check(p, 0, &script).unwrap();
}

/// Orders of events that once ended wrong, each as short as it gets.
#[test]
fn rare_orders_end_right() {
    let post = |at, by| {
        let mention = false;
        Step::Change(Change::Post { at, by, mention })
    };
    let mention = |at, by| {
        let mention = true;
        Step::Change(Change::Post { at, by, mention })
    };
    let many = |at, n| Step::Change(Change::PostMany { at, n });
    let delete = |at, which, n| Step::Change(Change::Delete { at, which, n });
    let react = |which, by| {
        let (at, emoji, add) = (0, 0, true);
        Step::Change(Change::React {
            at,
            which,
            by,
            emoji,
            add,
        })
    };
    let reply = |by, to| Step::Change(Change::Reply { at: 0, by, to });
    let send = Step::Act(Act::Send { w: 0, reply: None });
    let cut = Step::Net(Net::Cut { read: false });
    let wait = |ms| Step::Net(Net::Wait(ms));
    let look_away = Step::View(View::Look { focused: false });
    let start = |at, which| Step::Change(Change::StartThread { at, which });
    let thread = |t| Step::View(View::Thread(t));

    let threads = Parts {
        reading: true,
        threads: true,
        ..Parts::default()
    };
    let drops = Parts {
        drops: true,
        marks: true,
        ..Parts::default()
    };
    let paging = Parts {
        paging: true,
        marks: true,
        ..Parts::default()
    };
    let cases: Vec<(&str, Parts, usize, Vec<Step>)> = vec![
        (
            "others write after the viewer in a thread, before its follow",
            threads,
            0,
            vec![
                post(0, 0),
                post(0, 0),
                look_away,
                post(0, 0),
                start(0, 0),
                thread(Some(0)),
                post(11, 68),
                post(5, 27),
            ],
        ),
        (
            "the mention that started a follow is deleted, a reply stays",
            Parts {
                channels: true,
                ..threads
            },
            0,
            vec![
                many(46, 3),
                post(0, 0),
                start(45, 0),
                thread(Some(0)),
                Step::Act(Act::Unread { w: 0, which: 0 }),
                mention(91, 0),
                post(31, 0),
                look_away,
                delete(191, 187, 1),
            ],
        ),
        (
            "the viewer wrote before the thread was open",
            threads,
            0,
            vec![
                post(0, 0),
                start(0, 0),
                post(1, 29),
                Step::Net(Net::Flow),
                Step::Change(Change::ReadElsewhere { at: 19 }),
                thread(Some(0)),
                Step::Act(Act::Unread { w: 0, which: 0 }),
                thread(None),
                post(35, 0),
            ],
        ),
        (
            "a mention in the thread being read, before its follow",
            Parts {
                sends: true,
                drops: true,
                ..threads
            },
            0,
            vec![
                post(0, 17),
                start(0, 0),
                thread(Some(0)),
                Step::Net(Net::Answer(43)),
                Step::Net(Net::Read(1)),
                mention(19, 3),
                wait(600),
                look_away,
            ],
        ),
        (
            "a channel is opened and left while messages come",
            Parts {
                channels: true,
                sends: true,
                drops: true,
                threads: true,
                ..Parts::default()
            },
            1,
            vec![
                wait(100),
                post(0, 0),
                Step::View(View::Dm(true)),
                Step::Net(Net::Answer(36)),
                post(0, 11),
                Step::Net(Net::Read(1)),
                post(108, 0),
                Step::View(View::Main(29)),
                Step::Net(Net::Answer(20)),
                Step::View(View::Main(74)),
                Step::Net(Net::Answer(103)),
            ],
        ),
        (
            "a channel is left before the read that shows its new message",
            Parts {
                channels: true,
                sends: true,
                reading: true,
                ..Parts::default()
            },
            0,
            vec![
                Step::Act(Act::Unread { w: 0, which: 0 }),
                post(19, 9),
                Step::Net(Net::Dispatch(1)),
                Step::View(View::Main(151)),
                wait(100),
                wait(600),
                Step::View(View::Main(32)),
            ],
        ),
        (
            "all that was heard of is deleted, and older messages come",
            drops,
            5,
            vec![
                post(0, 0),
                Step::Net(Net::Flow),
                Step::Net(Net::Serve(0)),
                post(0, 0),
                delete(0, 105, 3),
                delete(0, 60, 3),
            ],
        ),
        (
            "a reaction whose row a resync does not reach",
            Parts {
                reading: true,
                ..drops
            },
            5,
            vec![
                delete(0, 0, 1),
                post(0, 29),
                react(13, 42),
                Step::Net(Net::Answer(0)),
                wait(100),
                Step::Net(Net::Fail(0)),
                cut,
                post(0, 0),
                post(0, 0),
            ],
        ),
        (
            "an own reaction that a drop swallowed",
            Parts {
                paging: true,
                sends: true,
                ..drops
            },
            10,
            vec![
                send,
                wait(100),
                Step::Act(Act::React {
                    w: 0,
                    which: 0,
                    emoji: 0,
                    add: true,
                }),
                cut,
                Step::Net(Net::Answer(0)),
                Step::View(View::Jump { w: 0, which: 27 }),
                send,
                post(0, 0),
                post(0, 0),
                send,
                post(0, 0),
                post(0, 0),
            ],
        ),
        (
            "a page read before an edit lands offline",
            Parts {
                channels: true,
                ..drops
            },
            0,
            vec![
                post(33, 0),
                post(40, 0),
                wait(100),
                Step::View(View::Main(215)),
                Step::Net(Net::Serve(19)),
                Step::Change(Change::Edit { at: 121, which: 0 }),
                delete(54, 0, 1),
                Step::Net(Net::Flow),
                cut,
                many(97, 5),
            ],
        ),
        (
            "a reply comes after the delete of what it answers",
            paging,
            9,
            vec![
                post(0, 0),
                delete(0, 0, 2),
                post(0, 0),
                post(0, 0),
                post(0, 0),
                wait(100),
                post(0, 0),
                many(0, 4),
                reply(0, 0),
                delete(0, 0, 1),
                many(0, 3),
                reply(41, 96),
                delete(0, 101, 2),
                Step::Net(Net::Swap),
            ],
        ),
        (
            "an own message comes after a later one",
            Parts {
                marks: true,
                reading: true,
                ..Parts::default()
            },
            2,
            vec![
                post(0, 0),
                Step::Net(Net::Flow),
                Step::View(View::Bottom {
                    main: false,
                    dm: false,
                    thread: false,
                }),
                mention(0, 27),
                wait(600),
                post(0, 53),
                Step::Change(Change::Ask { at: 0 }),
                Step::Net(Net::Swap),
            ],
        ),
        (
            "a delete between the two reads of a channel, and new messages",
            Parts {
                channels: true,
                sends: true,
                threads: true,
                ..paging
            },
            0,
            vec![
                many(139, 4),
                Step::Net(Net::Flow),
                Step::View(View::Main(35)),
                send,
                send,
                Step::Net(Net::Answer(5)),
                delete(205, 202, 1),
                send,
            ],
        ),
        (
            "a message sent again after its delete",
            Parts {
                channels: true,
                sends: true,
                reading: true,
                ..drops
            },
            0,
            vec![
                Step::View(View::Dm(true)),
                Step::Act(Act::Send { w: 43, reply: None }),
                Step::Net(Net::Cut { read: true }),
                delete(11, 0, 1),
            ],
        ),
        (
            "an own message comes late into a channel marked unread",
            Parts {
                marks: true,
                reading: true,
                ..Parts::default()
            },
            0,
            vec![
                Step::Net(Net::Read(1)),
                post(0, 0),
                mention(0, 45),
                post(0, 0),
                Step::Act(Act::Unread { w: 0, which: 16 }),
                post(0, 0),
                post(0, 140),
                post(0, 132),
                Step::Net(Net::Swap),
            ],
        ),
        (
            "a thread followed by hand while posts are on their way",
            Parts {
                threads: true,
                ..Parts::default()
            },
            0,
            vec![
                post(0, 0),
                start(0, 0),
                thread(Some(0)),
                wait(2500),
                post(103, 29),
                thread(None),
                many(91, 3),
                Step::Act(Act::Follow { which: 0, on: true }),
            ],
        ),
        (
            "a thread followed by hand after a message there",
            Parts {
                sends: true,
                ..threads
            },
            15,
            vec![
                delete(0, 0, 1),
                start(0, 154),
                Step::Net(Net::Flow),
                thread(Some(0)),
                Step::Net(Net::Flow),
                mention(215, 0),
                Step::Act(Act::Unread { w: 19, which: 0 }),
                Step::Net(Net::Answer(0)),
                Step::Change(Change::ReadElsewhere { at: 0 }),
                Step::Act(Act::Send {
                    w: 182,
                    reply: None,
                }),
                Step::Act(Act::Follow { which: 0, on: true }),
            ],
        ),
        (
            "a thread followed by hand right after writing there",
            Parts {
                sends: true,
                ..threads
            },
            0,
            vec![
                post(0, 0),
                start(0, 0),
                Step::Net(Net::Threads),
                thread(Some(0)),
                Step::Act(Act::Send {
                    w: 223,
                    reply: None,
                }),
                Step::Net(Net::Read(1)),
                Step::Change(Change::Reply {
                    at: 1,
                    by: 81,
                    to: 0,
                }),
                Step::Act(Act::Follow { which: 0, on: true }),
                Step::Net(Net::Dispatch(2)),
                look_away,
            ],
        ),
        (
            "own messages fill a page while the channel is read",
            Parts {
                channels: true,
                sends: true,
                ..Parts::default()
            },
            0,
            vec![
                Step::View(View::Main(65)),
                send,
                send,
                Step::Net(Net::Flow),
                Step::Net(Net::Answer(19)),
                post(151, 0),
                send,
                send,
                post(40, 2),
            ],
        ),
        (
            "read to the end and marked unread while its focus is on its way",
            Parts {
                channels: true,
                ..Parts {
                    reading: true,
                    ..paging
                }
            },
            1,
            vec![
                post(68, 29),
                many(0, 3),
                Step::View(View::Main(43)),
                Step::Net(Net::Answer(104)),
                post(21, 137),
                Step::View(View::Main(48)),
                many(233, 3),
                Step::View(View::Seen { w: 0, which: 0 }),
                Step::Act(Act::Unread { w: 0, which: 0 }),
                Step::Net(Net::Flow),
                cut,
            ],
        ),
        (
            "a thread ends and another starts at the same message",
            Parts {
                channels: true,
                threads: true,
                ..Parts::default()
            },
            0,
            vec![
                post(100, 0),
                wait(100),
                start(1, 0),
                mention(187, 0),
                Step::View(View::Main(91)),
                Step::View(View::Main(6)),
                Step::Net(Net::Answer(45)),
                Step::View(View::Main(19)),
                Step::Net(Net::Threads),
                Step::Change(Change::EndThread { which: 0 }),
                Step::Act(Act::Thread { which: 0 }),
            ],
        ),
        (
            "a read finds a poll before a delete and the counters of an older message",
            Parts {
                channels: true,
                threads: true,
                ..drops
            },
            1,
            vec![
                wait(100),
                Step::Net(Net::Answer(0)),
                delete(0, 0, 1),
                Step::View(View::Main(133)),
                post(0, 80),
                Step::View(View::Main(44)),
                Step::Net(Net::Dispatch(1)),
                Step::Net(Net::Read(1)),
                Step::Net(Net::Answer(156)),
                Step::Change(Change::Ask { at: 150 }),
                Step::Net(Net::Answer(0)),
            ],
        ),
        (
            "a read finds an answer before the counters of two marks",
            Parts {
                sends: true,
                ..Parts {
                    reading: true,
                    threads: true,
                    ..paging
                }
            },
            3,
            vec![
                send,
                Step::Act(Act::Unread { w: 0, which: 0 }),
                Step::Net(Net::Read(1)),
                Step::Change(Change::Edit { at: 0, which: 0 }),
                Step::Change(Change::ReadElsewhere { at: 0 }),
                reply(15, 0),
                Step::Net(Net::Serve(0)),
                Step::Net(Net::Answer(0)),
            ],
        ),
        (
            "deletes in a DM that its counters left out already",
            Parts {
                channels: true,
                ..Parts::default()
            },
            0,
            vec![Step::Net(Net::Read(1)), many(44, 4), delete(2, 70, 3)],
        ),
    ];
    let wrong: Vec<String> = (cases.into_iter())
        .filter_map(|(name, p, before, script)| {
            let e = check(p, before, &script).err()?;
            Some(format!("{name}: {e}"))
        })
        .collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
