//! A device that stays for long at a busy server: others talk, connections
//! are cut, the server restarts, the computer sleeps. Every round ends with
//! the device next to a fresh sign-in, and leaves no more tasks behind.
//!
//! `LONG_RUN_SECS` is how long (one short round without it), and
//! `LONG_RUN_SEED` walks a seed that failed again.

use std::collections::{BTreeMap, BTreeSet};
use std::env::var;
use std::time::Duration;

use owncord_core::VisiblePanes;
use owncord_proto::ChannelId;
use owncord_testserver::same;
use owncord_transport::test_support::TcpRelay;
use serde_json::json;
use tokio::time::{Instant, sleep};

use crate::harness::raw::RawClient;
use crate::harness::{Device, Server, password_sign_in};

/// A walk with cuts, outages, sleep and a server restart.
const SEED: u64 = 6;
/// What happens before the two are compared.
const STEPS: usize = 60;
const CHANNELS: usize = 5;
/// Tasks alive after a round, the test's own included: between 20 and 30,
/// however many rounds.
const MOST_TASKS: usize = 50;
/// A hint of a new message waits up to a second at the server, and one that
/// waits when the device is cut off is lost.
const HINTED: Duration = Duration::from_secs(3);
/// How long the two have to agree.
const AGREE: Duration = Duration::from_secs(20);

struct Run {
    server: Server,
    relay: TcpRelay,
    stays: Device,
    /// Another device of the same account.
    elsewhere: RawClient,
    others: Vec<RawClient>,
    /// The text channels, then the DMs.
    channels: Vec<i64>,
    /// The newest messages: channel, id and who wrote it.
    messages: Vec<(i64, i64, usize)>,
    rng: fastrand::Rng,
    /// Channels whose unread count the server keeps from the device that
    /// stays, see `owncord-core/tests/settles.rs`.
    unsure: BTreeSet<i64>,
    /// When a text channel was last written in.
    written: BTreeMap<i64, Instant>,
    away: bool,
    text: u64,
    log: Vec<String>,
}

fn number(name: &str) -> Option<u64> {
    var(name).ok().map(|v| v.parse().unwrap())
}

fn ch(id: i64) -> ChannelId {
    ChannelId::new(id).unwrap()
}

impl Run {
    async fn start(seed: u64) -> Self {
        let server = Server::start().await;
        let seeded = server.seed().await;
        let relay = TcpRelay::start(([127, 0, 0, 1], server.port).into());
        let relay = relay.await.unwrap();
        let t = server.transport(server.port).await;
        let owner = RawClient::connect(&t, "owner").await;
        let mut channels = vec![seeded.general.get()];
        for n in 1..CHANNELS {
            let body = json!({"name": format!("room-{n}"), "type": "text", "category": "Rooms"});
            let made = (owner.admin("POST", "/api/v1/moderation/channels", body)).await;
            channels.push(made["id"].as_i64().unwrap());
        }
        let mut bob = RawClient::connect(&t, "bob").await;
        let mut dave = RawClient::connect(&t, "dave").await;
        let mut elsewhere = RawClient::connect(&t, "alice").await;
        let me = (elsewhere.me().await)["id"].clone();
        for other in [&mut bob, &mut dave] {
            let dm = json!({"recipient_id": me});
            let dm = other.admin("POST", "/api/v1/dms", dm).await;
            let dm = dm["channel_id"].as_i64().unwrap();
            other.say(dm, "may I?", json!({})).await;
            // The one accepted before is told once more.
            let request = loop {
                let told = elsewhere.wait("dm_request").await;
                if told["state"] == "pending" {
                    break told["id"].clone();
                }
            };
            let accept = format!("/api/v1/dm-requests/{request}/accept");
            elsewhere.admin("POST", &accept, json!({})).await;
            channels.push(dm);
        }
        let far = server.transport(relay.local_addr().port()).await;
        let mut stays = Device::new("the one that stays");
        let token = password_sign_in(&far, "alice").await;
        stays.connect(far, token, seeded.general).await;
        let mut run = Self {
            server,
            relay,
            stays,
            elsewhere,
            others: vec![owner, bob, dave],
            channels,
            messages: Vec::new(),
            rng: fastrand::Rng::with_seed(seed),
            unsure: BTreeSet::new(),
            written: BTreeMap::new(),
            away: false,
            text: 0,
            log: Vec::new(),
        };
        for channel in run.channels.clone() {
            run.say(channel).await;
        }
        // These stay: nobody deletes what is not listed, so no channel is
        // ever empty.
        run.messages.clear();
        run
    }

    fn note(&mut self, what: &str, of: impl std::fmt::Debug) {
        self.log.push(format!("{what} {of:?}"));
        if self.log.len() > 400 {
            self.log.drain(..200);
        }
    }

    fn words(&mut self) -> String {
        self.text += 1;
        let more = "word ".repeat(self.rng.usize(0..40));
        format!("text {} {more}", self.text).trim().to_owned()
    }

    /// Who may write in a channel: a DM has two people.
    fn writer(&mut self, channel: i64) -> usize {
        match self.channels.iter().position(|c| *c == channel) {
            Some(n) if n >= CHANNELS => n - CHANNELS + 1,
            _ => self.rng.usize(0..self.others.len()),
        }
    }

    fn channel(&mut self) -> i64 {
        self.rng.choice(self.channels.clone()).unwrap()
    }

    async fn say(&mut self, channel: i64) {
        let (who, text) = (self.writer(channel), self.words());
        let extra = match self.rng.u32(0..5) {
            0 => (self.messages.iter().rfind(|m| m.0 == channel)).map(|m| m.1),
            _ => None,
        };
        let extra = extra.map_or(json!({}), |m| json!({"reply_to": m}));
        let id = self.others[who].say(channel, &text, extra).await;
        self.note("said", (channel, id, who));
        if self.channels[..CHANNELS].contains(&channel) {
            self.written.insert(channel, Instant::now());
        }
        self.messages.push((channel, id, who));
        if self.messages.len() > 300 {
            self.messages.remove(0);
        }
    }

    async fn somebody_does(&mut self) {
        let Some((channel, id, who)) = self.rng.choice(self.messages.clone()) else {
            return;
        };
        let kind = self.rng.u32(0..6);
        self.note("does", (kind, channel, id, who));
        let text = self.words();
        let by = &mut self.others[who];
        match kind {
            0 | 1 => {
                (by.send("chat_edit", json!({"message_id": id, "content": text}))).await;
            }
            2 => {
                self.unsure.insert(channel);
                self.messages.retain(|m| m.1 != id);
                by.send("chat_delete", json!({"message_id": id})).await;
            }
            3 => {
                by.send("reaction_add", json!({"message_id": id, "emoji": "👍"}))
                    .await
            }
            4 => {
                let status = ["idle", "dnd", "online"][self.rng.usize(0..3)];
                by.send("presence_update", json!({"status": status})).await;
            }
            _ => {
                by.send("typing_start", json!({"channel_id": channel}))
                    .await
            }
        }
    }

    async fn done_elsewhere(&mut self) {
        let channel = self.channel();
        let kind = self.rng.u32(0..4);
        let last = self.messages.iter().rfind(|m| m.0 == channel).map(|m| m.1);
        let Some(last) = last else { return };
        self.note("elsewhere", (kind, channel, last));
        match kind {
            0 => {
                self.unsure.insert(channel);
                let p = json!({"channel_id": channel, "message_id": last});
                self.elsewhere.send("mark_unread", p).await;
            }
            1 => {
                self.unsure.insert(channel);
                let p = json!({"channel_id": channel, "message_id": last});
                self.elsewhere.send("mark_read", p).await;
            }
            2 => {
                self.unsure.insert(channel);
                let text = self.words();
                self.elsewhere.say(channel, &text, json!({})).await;
            }
            _ => {
                let p = json!({"message_id": last, "emoji": "🎉"});
                self.elsewhere.send("reaction_add", p).await;
            }
        }
    }

    fn show(&self, channel: i64, focused: bool) {
        self.stays.h().navigate(VisiblePanes {
            session_id: self.stays.sid,
            main_channel: Some(ch(channel)),
            window_focused: focused,
            main_at_bottom: true,
            ..VisiblePanes::default()
        });
    }

    fn reader_does(&mut self) {
        let channel = self.channel();
        let kind = self.rng.u32(0..4);
        match kind {
            0 => {
                let text = self.words();
                let h = self.stays.h();
                let _ = h.send_message(self.stays.sid(), ch(channel), text);
                self.note("reader writes", channel);
            }
            _ => {
                let focused = self.rng.u32(0..4) > 0;
                self.show(channel, focused);
                self.note("reader opens (channel, focused)", (channel, focused));
            }
        }
    }

    async fn goes_wrong(&mut self) {
        let kind = self.rng.u32(0..12);
        self.note("wrong", kind);
        let just = self.written.iter().filter(|(_, at)| at.elapsed() < HINTED);
        self.unsure.extend(just.map(|(channel, _)| *channel));
        match kind {
            0..4 => self.relay.cut(),
            4..8 => {
                self.relay.set_down(true);
                self.relay.cut();
                self.away = true;
            }
            8 => {
                self.relay.set_hold(true);
                sleep(Duration::from_millis(self.rng.u64(0..3000))).await;
                self.relay.set_hold(false);
            }
            9 | 10 => {
                let slept = Duration::from_secs(self.rng.u64(10..90_000));
                self.stays.h().woke(slept);
            }
            _ => {
                self.server.restart(self.rng.bool()).await;
                for raw in self.others.iter_mut().chain([&mut self.elsewhere]) {
                    *raw = raw.again(0).await;
                }
            }
        }
    }

    async fn step(&mut self) {
        match self.rng.u32(0..40) {
            0..20 => {
                let channel = self.channel();
                self.say(channel).await;
            }
            20 => {
                // Now and then more than the server can play back.
                let most = if self.rng.u32(0..12) == 0 { 1200 } else { 100 };
                let (channel, n) = (self.channel(), self.rng.usize(5..most));
                self.note("a burst of", n);
                for _ in 0..n {
                    self.say(channel).await;
                    // Each account may write ten a second.
                    sleep(Duration::from_millis(110)).await;
                }
            }
            21..28 => self.somebody_does().await,
            28..31 => self.done_elsewhere().await,
            31..37 => self.reader_does(),
            _ => self.goes_wrong().await,
        }
        if self.away && self.rng.u32(0..4) == 0 {
            self.note("back", ());
            self.relay.set_down(false);
            self.away = false;
        }
        sleep(Duration::from_millis(self.rng.u64(100..400))).await;
        self.stays.pump();
        self.stays.groups.clear();
    }

    /// Compares the device with a fresh sign-in.
    async fn settle(&mut self, seed: u64) {
        self.relay.set_down(false);
        self.away = false;
        self.stays.wait_connected().await;
        let t = self.server.transport(self.server.port).await;
        let mut fresh = Device::new("a fresh sign-in");
        let token = password_sign_in(&t, "alice").await;
        fresh
            .open(t.clone(), token.clone(), ch(self.channels[0]), false)
            .await;
        let unsure = std::mem::take(&mut self.unsure);
        self.agree(&mut fresh, seed, |a, b| {
            let mut wrong = same::lists(&a.view, &b.view);
            wrong.extend(same::unread(&a.view, &b.view, |c| {
                unsure.contains(&c.get())
            }));
            wrong
        })
        .await;
        for channel in self.channels.clone() {
            self.show(channel, true);
            fresh.h().navigate(VisiblePanes {
                session_id: fresh.sid,
                main_channel: Some(ch(channel)),
                window_focused: true,
                main_at_bottom: true,
                ..VisiblePanes::default()
            });
            self.agree(&mut fresh, seed, |a, b| {
                let mut wrong = same::messages(&a.view, &b.view, ch(channel));
                wrong.extend(same::threads(&a.view, &b.view, ch(channel)));
                if b.view
                    .server_ids(owncord_core::WindowKey(ch(channel)))
                    .is_empty()
                {
                    wrong.push("no messages yet".to_owned());
                }
                // Read once the window is known to be whole, not sooner.
                for (view, who) in [(&a.view, "stayed"), (&b.view, "fresh")] {
                    let row = view.unread.get(&ch(channel));
                    if row.is_some_and(|row| row.unread > 0) {
                        wrong.push(format!("open and not read: {who} {row:?}"));
                    }
                }
                wrong
            })
            .await;
        }
        self.agree(&mut fresh, seed, |a, b| {
            same::unread(&a.view, &b.view, |_| false)
        })
        .await;
        self.stays.assert_protocol_clean();
        fresh.stop().await;
        // The server keeps 25 sign-ins of an account and drops the oldest.
        t.logout(&token).await.unwrap();
    }

    async fn agree(
        &mut self,
        fresh: &mut Device,
        seed: u64,
        differ: impl Fn(&Device, &Device) -> Vec<String>,
    ) {
        let end = Instant::now() + AGREE;
        loop {
            self.stays.pump();
            fresh.pump();
            let wrong = differ(&self.stays, fresh);
            if wrong.is_empty() {
                return;
            }
            if Instant::now() > end {
                panic!(
                    "LONG_RUN_SEED={seed}: not as a fresh sign-in\n{}\n{}",
                    self.log.join("\n"),
                    wrong.join("\n")
                );
            }
            sleep(Duration::from_millis(50)).await;
        }
    }
}

fn own_memory_kb() -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    let line = status.lines().find(|l| l.starts_with("RssAnon")).unwrap();
    line.split_whitespace().nth(1).unwrap().parse().unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs the pinned OwnCord server: scripts/realserver.sh test"]
async fn a_device_that_stays_for_long_shows_what_a_fresh_sign_in_shows() {
    let seed = number("LONG_RUN_SEED").unwrap_or(SEED);
    let end = Instant::now() + Duration::from_secs(number("LONG_RUN_SECS").unwrap_or(1));
    let mut run = Run::start(seed).await;
    let mut round = 0;
    while round == 0 || Instant::now() < end {
        round += 1;
        for _ in 0..STEPS {
            run.step().await;
        }
        run.settle(seed).await;
        let tasks = tokio::runtime::Handle::current()
            .metrics()
            .num_alive_tasks();
        println!(
            "round {round}: {} KB, {tasks} tasks, {} texts",
            own_memory_kb(),
            run.text
        );
        assert!(
            tasks < MOST_TASKS,
            "LONG_RUN_SEED={seed}: {tasks} tasks left"
        );
    }
    run.stays.stop().await;
}
