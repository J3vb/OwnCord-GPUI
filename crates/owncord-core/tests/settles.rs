//! A session that stayed shows what a fresh sign-in shows, whatever happened
//! to it: random walks of messages, marks, DMs, cuts and restarts, and then
//! the two next to each other ([`owncord_testserver::same`]).
//!
//! A pull request walks the same [`SEEDS`] every time. `SETTLES_WALKS=500`
//! (nightly) walks that many new ones, and a walk that fails prints its seed:
//! `SETTLES_SEED=<seed>` walks it again.

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]
#![allow(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]

mod common;

use std::collections::BTreeSet;
use std::env::var;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use owncord_core::RequestDecision;
use owncord_proto::ChannelId;
use owncord_testserver::{FakeServer, VirtualDevice, same};
use serde_json::{Value, json};
use tokio::time::sleep;

use common::device::Device;
use common::{Harness, ME, ch};

/// The walks of every run.
const SEEDS: std::ops::Range<u64> = 1..31;
/// What happens in one walk.
const STEPS: usize = 40;
const ANN: i64 = 8;
const BEN: i64 = 9;
/// The text channels.
const CHANNELS: [i64; 2] = [1, 2];
/// Long enough for every frame, retry and mark that is still to come.
const SETTLED: Duration = Duration::from_secs(20);

struct Walk {
    server: FakeServer,
    /// The device that stays.
    stays: Harness,
    /// Another device of the same account.
    elsewhere: VirtualDevice,
    ann: VirtualDevice,
    rng: fastrand::Rng,
    dms: Vec<i64>,
    /// Channels and DMs whose unread count the server keeps from the device
    /// that stays: it tells nobody of a message deleted in a channel they do
    /// not have open, nor another device that writing in one read it, and a
    /// mark made while a device is away is not told later. A hint that waits
    /// for its second is lost to a device that is cut off meanwhile (the
    /// server replays none). A channel being
    /// read shows no badge either when another device marks it unread.
    unsure: BTreeSet<i64>,
    /// Marked on the other device at this very moment.
    marked_now: BTreeSet<i64>,
    /// The device that stays lost its connection at this very moment.
    lost_now: bool,
    /// What happened, for the failure.
    log: Vec<String>,
}

impl Walk {
    async fn start(seed: u64) -> Self {
        let server = FakeServer::new();
        for (token, id, name) in [
            ("stays", ME, "me"),
            ("elsewhere", ME, "me"),
            ("fresh", ME, "me"),
            ("ann", ANN, "ann"),
        ] {
            server.add_account(token, id, name);
        }
        server.keep_sidebar_pins(ME, &[]);
        let mut stays = Harness::start(&server, "stays", ME);
        stays.connected().await;
        Self {
            stays,
            elsewhere: server.virtual_device("elsewhere"),
            ann: server.virtual_device("ann"),
            server,
            rng: fastrand::Rng::with_seed(seed),
            dms: Vec::new(),
            unsure: BTreeSet::new(),
            marked_now: BTreeSet::new(),
            lost_now: false,
            log: Vec::new(),
        }
    }

    /// Something happens; now and then the next thing at the same moment.
    async fn step(&mut self) {
        let (channel, message) = self.somewhere();
        match self.rng.u32(0..20) {
            0..8 => self.somebody_does(channel, message),
            8..11 => self.in_dms(),
            11..15 => self.done_elsewhere(channel, message),
            15..18 => self.reader_does(channel),
            _ => self.goes_wrong(),
        }
        if self.rng.u32(0..3) > 0 {
            sleep(Duration::from_millis(self.rng.u64(1..5000))).await;
            self.stays.shown();
            self.marked_now.clear();
            self.lost_now = false;
        }
    }

    /// A text channel or an open DM, and a message in it.
    fn somewhere(&mut self) -> (i64, Option<i64>) {
        let all: Vec<i64> = CHANNELS.iter().chain(&self.dms).copied().collect();
        let channel = self.rng.choice(all).unwrap();
        (channel, self.rng.choice(self.server.message_ids(channel)))
    }

    /// Whether the reader is reading `channel` on the device that stays.
    fn reads(&self, channel: i64) -> bool {
        let panes = *self.stays.panes.borrow();
        let at_its_end = panes.window_focused && panes.main_at_bottom;
        at_its_end && panes.main_channel == Some(ch(channel))
    }

    fn note(&mut self, what: &str, of: impl std::fmt::Debug) {
        self.log.push(format!("{what} {of:?}"));
    }

    fn words(&mut self) -> String {
        format!("words {}", self.rng.u32(0..1000))
    }

    /// Ann or Ben does something in a channel or DM.
    fn somebody_does(&mut self, channel: i64, message: Option<i64>) {
        let text = self.words();
        let kind = self.rng.u32(0..10);
        self.note("somebody", (kind, channel, message));
        match (kind, message) {
            (0..3, _) | (_, None) => drop(self.server.post(channel, BEN, &text)),
            (3, Some(m)) => {
                let reply = json!({"channel_id": channel, "content": text, "reply_to": m});
                self.ann.send("chat_send", reply);
            }
            (4, _) => (self.ann).send("chat_send", json!({"channel_id": channel, "content": text})),
            (5, Some(m)) => {
                (self.ann).send("chat_edit", json!({"message_id": m, "content": text}));
            }
            (6, Some(m)) => {
                if CHANNELS.contains(&channel) {
                    self.unsure.insert(channel);
                }
                self.server.delete(channel, m);
            }
            (7, Some(m)) => {
                let (who, add) = (self.rng.i64(ANN..=BEN), self.rng.u32(0..3) > 0);
                self.server.react(m, who, "👍", add);
            }
            (8, Some(m)) if CHANNELS.contains(&channel) => {
                let thread = json!({"channel_id": channel, "message_id": m, "name": text});
                self.ann.send("thread_create", thread);
            }
            _ => {
                let status = ["idle", "dnd", "online"][self.rng.usize(0..3)];
                self.server.choose_status(ANN, status);
            }
        }
    }

    /// DMs come and go.
    fn in_dms(&mut self) {
        let kind = self.rng.u32(0..6);
        let dm = self.rng.choice(self.dms.clone());
        self.note("dms", (kind, dm));
        let text = self.words();
        match (kind, dm) {
            (0, _) if self.dms.len() < 4 => {
                let dm = self.server.add_dm(20 + self.dms.len() as i64, 0);
                self.dms.push(dm);
                self.server.announce_dm(dm);
            }
            (1, _) if self.dms.len() < 4 => {
                let sender = 30 + self.dms.len() as i64;
                let request = self.server.add_dm_request(ME, sender, &text);
                (self.server).decide_request_elsewhere(ME, request, RequestDecision::Accept);
                (self.dms).push(self.server.dm_request_channel(request).unwrap());
            }
            (2, Some(dm)) => self.stays.show(ch(dm)),
            (_, Some(dm)) => drop(self.server.post(dm, BEN, &text)),
            _ => {}
        }
    }

    /// The account's other device does something.
    fn done_elsewhere(&mut self, channel: i64, message: Option<i64>) {
        let text = self.words();
        let kind = self.rng.u32(0..6);
        self.note("elsewhere", (kind, channel, message));
        let away = self.lost_now || !self.stays.is_connected();
        let unsure = match kind {
            0 => away || self.reads(channel),
            1 => away,
            5 => CHANNELS.contains(&channel),
            _ => false,
        };
        if unsure {
            self.unsure.insert(channel);
        }
        if kind < 2 {
            self.marked_now.insert(channel);
        }
        let at = |more: Value| {
            let mut p = json!({"channel_id": channel, "message_id": message});
            for (k, v) in more.as_object().into_iter().flatten() {
                p[k] = v.clone();
            }
            p
        };
        let (kind, payload) = match (kind, message) {
            (0, Some(_)) => ("mark_unread", at(json!({}))),
            (1, Some(_)) => ("mark_read", at(json!({}))),
            (2, Some(_)) => ("reaction_add", at(json!({"emoji": "🎉"}))),
            (3, Some(_)) => ("reaction_remove", at(json!({"emoji": "🎉"}))),
            (4, _) => (
                "sidebar_pin",
                json!({"channel_id": channel, "pinned": self.rng.bool()}),
            ),
            _ => (
                "chat_send",
                json!({"channel_id": channel, "content": text, "attachments": []}),
            ),
        };
        self.elsewhere.send(kind, payload);
    }

    /// The reader at the device that stays does something.
    fn reader_does(&mut self, channel: i64) {
        let text = self.words();
        let kind = self.rng.u32(0..4);
        self.note("reader", (kind, channel));
        match kind {
            0 => drop(self.stays.handle.send_message(ch(channel), text)),
            1 => (self.stays.panes).send_modify(|p| p.window_focused = !p.window_focused),
            2 => (self.stays.panes).send_modify(|p| p.main_at_bottom = !p.main_at_bottom),
            _ => self.stays.show(ch(channel)),
        }
        // It may start to read a channel before the mark made elsewhere at
        // this very moment comes.
        let read = self.marked_now.iter().filter(|c| self.reads(**c));
        self.unsure.extend(read.copied().collect::<Vec<_>>());
    }

    fn goes_wrong(&mut self) {
        let kind = self.rng.u32(0..6);
        self.note("wrong", kind);
        self.unsure.append(&mut self.marked_now);
        self.unsure.extend(self.server.waiting_hints());
        self.lost_now = true;
        match kind {
            0 => {
                let seq = self.server.seq() + self.rng.u64(0..5);
                self.server.restart_process(seq);
                self.elsewhere = self.server.virtual_device("elsewhere");
                self.ann = self.server.virtual_device("ann");
            }
            1 => {
                self.server.lose_frame("stays");
                // The next frame shows the gap.
                self.server.choose_status(ANN, "idle");
            }
            _ => {
                self.stays.conn().fail_next_dials(self.rng.usize(0..4));
                self.server.cut_token("stays");
            }
        }
    }

    /// Signs in anew and says what the device that stayed shows otherwise.
    async fn end(mut self) -> Vec<String> {
        // It notices a cut of this very moment first.
        sleep(Duration::from_millis(1)).await;
        self.stays.connected().await;
        settle(&mut self.stays).await;
        let mut fresh = Harness::start(&self.server, "fresh", ME);
        // Nobody looks at it yet, so it reads nothing.
        fresh.panes.send_modify(|p| p.window_focused = false);
        fresh.connected().await;
        settle(&mut fresh).await;
        let (a, b) = (self.stays.shown(), fresh.shown());
        let mut wrong = same::lists(a, b);
        let unsure = |c: ChannelId| self.unsure.contains(&c.get());
        wrong.extend(same::unread(a, b, unsure));

        for device in [&self.stays, &fresh] {
            (device.panes).send_modify(|p| (p.window_focused, p.main_at_bottom) = (true, true));
        }
        for channel in CHANNELS.iter().chain(&self.dms).copied() {
            for device in [&mut self.stays, &mut fresh] {
                device.show(ch(channel));
                settle(device).await;
            }
            let (a, b) = (self.stays.shown(), fresh.shown());
            wrong.extend(same::messages(a, b, ch(channel)));
            wrong.extend(same::threads(a, b, ch(channel)));
        }
        // Both have read everything now.
        let (a, b) = (self.stays.shown(), fresh.shown());
        wrong.extend(same::unread(a, b, |_| false));
        self.stays.finish().await;
        fresh.finish().await;
        wrong
    }
}

/// Gives `device` time for everything that is still on its way.
async fn settle(device: &mut Harness) {
    sleep(SETTLED).await;
    device.shown();
}

/// The seeds to walk.
fn seeds() -> std::ops::Range<u64> {
    let number = |name| var(name).ok().map(|v| v.parse::<u64>().unwrap());
    if let Some(seed) = number("SETTLES_SEED") {
        return seed..seed + 1;
    }
    let Some(walks) = number("SETTLES_WALKS") else {
        return SEEDS;
    };
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    let first = now.as_secs() * 1_000;
    first..first + walks
}

#[tokio::test(start_paused = true)]
async fn a_session_that_stayed_shows_what_a_fresh_sign_in_shows() {
    let mut failed = Vec::new();
    for seed in seeds() {
        let mut walk = Walk::start(seed).await;
        for _ in 0..STEPS {
            walk.step().await;
        }
        let log = walk.log.join(", ");
        let wrong = walk.end().await;
        if !wrong.is_empty() {
            println!("SETTLES_SEED={seed}\n{log}\n{}\n", wrong.join("\n"));
            failed.push(seed);
        }
    }
    assert!(failed.is_empty(), "these walks did not settle: {failed:?}");
}
