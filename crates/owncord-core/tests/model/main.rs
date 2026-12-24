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
use steps::{Change, Net, Parts, Step, View, parts, steps};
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
    check::marked(c, &s.world, &s.silent)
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
