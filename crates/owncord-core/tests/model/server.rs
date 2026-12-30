//! The road between [`World`] and the client: the server's queues, its
//! sequence numbers and resumes, one socket and the history routes. Nothing
//! moves by itself: every step is one the test takes, in any order the
//! server allows.

mod changes;
mod commands;

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use serde_json::{Value, json};
use tokio::sync::{mpsc, oneshot};
use tokio::time::{Duration, Instant};

use crate::world::{Kind, ME, PAGE, World};

/// Frames on their way to one client.
const QUEUE: usize = 8192;

/// One event for the readers of a channel.
#[derive(Debug, Clone)]
struct Frame {
    kind: &'static str,
    payload: Value,
    /// Its channel; a DM's reaches every participant.
    topic: Option<i64>,
    /// Who caused it, and the messages it is about.
    by: i64,
    about: Vec<i64>,
}

#[derive(Debug)]
enum Out {
    Plain(String),
    Sequenced(u64, Frame),
}

#[derive(Debug)]
pub struct Conn {
    pub id: u64,
    authed: bool,
    /// Its `ready` is not read from the database yet; live frames wait.
    owes_ready: bool,
    focus: Option<i64>,
    thread: Option<i64>,
    normal: VecDeque<Out>,
    /// Sent when nothing else waits.
    low: VecDeque<String>,
    cseq: u64,
    wire: VecDeque<String>,
    pub uplink: VecDeque<String>,
    client: mpsc::Sender<String>,
}

/// What a REST call asks for.
#[derive(Debug, Clone, Copy)]
pub enum Ask {
    Latest(i64),
    Before(i64, i64),
    After(i64, i64),
    One(i64, i64),
    Around(i64, i64),
    Thread(i64),
    Pin(i64, bool),
    Dms,
}

type Answer = Result<Value, u16>;

#[derive(Debug)]
pub struct Call {
    pub ask: Ask,
    served: Option<Answer>,
    tx: oneshot::Sender<Answer>,
}

/// A channel's unread hints not sent yet.
#[derive(Debug, Default)]
struct Hint {
    latest: (i64, i64),
    mention: Option<(i64, i64)>,
    since: Option<Instant>,
}

#[derive(Debug, Default)]
pub struct Server {
    pub world: World,
    pub conn: Option<Conn>,
    pub calls: Vec<Call>,
    /// The next resume takes the full `ready`.
    pub forget: bool,
    /// Calls and frames that asked for something so far.
    pub asked: u64,
    conns: u64,
    hub: VecDeque<Frame>,
    ring: Vec<(u64, Frame)>,
    hints: BTreeMap<i64, Hint>,
    /// How far the viewer read, as the hints know it.
    hint_read: BTreeMap<i64, i64>,
    mentions: Vec<(Instant, i64, i64)>,
    threads: BTreeMap<i64, Instant>,
    marks: VecDeque<Instant>,
    /// Channels whose counters the next `ready` settles: something moved
    /// them on the server without a frame of its own, such as a message of
    /// the viewer from another device. They are compared after it.
    pub silent: BTreeSet<i64>,
    /// The silent threads whose follow is what the client missed: reading
    /// one tells its counters, and not that.
    follows_lost: BTreeSet<i64>,
    /// Channels opened while a hint of them waited, until that hint goes out
    /// or a read is answered while they are open: the client was told nothing
    /// of one that it left before.
    pub untold: BTreeSet<i64>,
    /// Channels hinted at since they were last opened.
    hinted: BTreeSet<i64>,
    /// Messages stored by `client_message_id`.
    pub receipts: BTreeMap<String, i64>,
}

fn text(kind: &str, payload: &Value, seq: Option<(u64, u64)>, id: Option<&str>) -> String {
    let mut f = json!({"type": kind, "payload": payload});
    if let Some((seq, cseq)) = seq {
        f["seq"] = json!(seq);
        f["cseq"] = json!(cseq);
    }
    if let Some(id) = id {
        f["id"] = json!(id);
    }
    f.to_string()
}

impl Server {
    pub fn new() -> Self {
        Self {
            world: World::new(),
            ..Self::default()
        }
    }

    // --- the socket -------------------------------------------------------

    /// A new socket; the one before it is gone.
    pub fn accept(&mut self) -> (u64, mpsc::Receiver<String>) {
        self.cut();
        let (client, rx) = mpsc::channel(QUEUE);
        self.conns += 1;
        self.conn = Some(Conn {
            id: self.conns,
            authed: false,
            owes_ready: false,
            focus: None,
            thread: None,
            normal: VecDeque::new(),
            low: VecDeque::new(),
            cseq: 0,
            wire: VecDeque::new(),
            uplink: VecDeque::new(),
            client,
        });
        (self.conns, rx)
    }

    /// The socket breaks. Counters, hints and follows are no part of a
    /// resume: those on their way go with it.
    pub fn cut(&mut self) {
        let Some(c) = self.conn.take() else { return };
        self.silent.extend(self.hints.keys());
        let plain = |o: Out| match o {
            Out::Plain(t) => Some(t),
            Out::Sequenced(..) => None,
        };
        let lost = c.normal.into_iter().filter_map(plain);
        for t in lost.chain(c.low).chain(c.wire) {
            let f: Value = serde_json::from_str(&t).unwrap();
            let p = &f["payload"];
            match f["type"].as_str() {
                Some("read_state" | "mention_count") => {
                    self.silent.extend(p["channel_id"].as_i64());
                }
                Some("thread_follow_update") => {
                    self.follow_lost(p["thread_id"].as_i64());
                }
                Some("thread_create_ok") => {
                    self.follow_lost(p["thread"]["id"].as_i64());
                }
                Some("channel_activity") => {
                    let all = p["channels"].as_array().unwrap();
                    self.silent
                        .extend(all.iter().filter_map(|e| e["channel_id"].as_i64()));
                }
                _ => {}
            }
        }
    }

    fn follow_lost(&mut self, thread: Option<i64>) {
        self.silent.extend(thread);
        self.follows_lost.extend(thread);
    }

    /// Whether the client signed in on the socket.
    pub fn connected(&self) -> bool {
        self.conn.as_ref().is_some_and(|c| c.authed)
    }

    /// Whether the events of `ch` reach the socket.
    pub fn hears(&self, ch: i64) -> bool {
        let dm = (self.world.channels.get(&ch)).is_some_and(|c| c.kind == Kind::Dm);
        let looks = |c: &Conn| c.focus == Some(ch) || c.thread == Some(ch);
        dm || self.conn.as_ref().is_some_and(looks)
    }

    /// Reads up to `n` frames of the client.
    pub fn read(&mut self, n: usize) {
        for _ in 0..n {
            let frame = self.conn.as_mut().and_then(|c| c.uplink.pop_front());
            let Some(frame) = frame else { return };
            let f: Value = serde_json::from_str(&frame).unwrap();
            self.on_client(&f);
        }
    }

    /// Hands up to `n` channel events to the sockets that listen.
    pub fn dispatch(&mut self, n: usize) {
        for _ in 0..n {
            let Some(f) = self.hub.pop_front() else {
                return;
            };
            self.sequence(f);
        }
    }

    /// Writes up to `n` queued frames to the socket.
    pub fn pump(&mut self, n: usize) {
        for _ in 0..n {
            let Some(c) = self.conn.as_mut().filter(|c| c.authed) else {
                return;
            };
            if c.owes_ready {
                c.owes_ready = false;
                // It says all this better.
                c.low.clear();
                self.silent.clear();
                self.untold.clear();
                self.follows_lost.clear();
                let ready = text("ready", &self.world.ready(), None, None);
                c.wire.push_back(ready);
                continue;
            }
            match c.normal.pop_front() {
                Some(Out::Plain(t)) => c.wire.push_back(t),
                Some(Out::Sequenced(seq, f)) => {
                    c.cseq += 1;
                    let t = text(f.kind, &f.payload, Some((seq, c.cseq)), None);
                    c.wire.push_back(t);
                }
                None => {
                    let Some(t) = c.low.pop_front() else { return };
                    c.wire.push_back(t);
                }
            }
        }
    }

    /// Lets up to `n` written frames arrive.
    pub fn deliver(&mut self, n: usize) {
        if let Some(c) = &mut self.conn {
            for t in c.wire.drain(..n.min(c.wire.len())) {
                let _ = c.client.try_send(t);
            }
        }
    }

    /// Everything waiting arrives, in both directions. Returns whether there
    /// was anything.
    pub fn flow(&mut self) -> bool {
        let mut any = false;
        loop {
            self.read(usize::MAX);
            self.dispatch(usize::MAX);
            self.pump(1000);
            let waits = self.conn.as_ref().is_some_and(|c| !c.wire.is_empty());
            self.deliver(usize::MAX);
            if !waits {
                return any;
            }
            any = true;
        }
    }

    /// The last two events came from handlers that ran at the same time.
    pub fn swap(&mut self) {
        let n = self.hub.len();
        if n < 2 {
            return;
        }
        let (a, b) = (&self.hub[n - 2], &self.hub[n - 1]);
        let born = a.kind == "chat_message" && b.about.contains(&a.about[0]);
        // Of a pin and an unpin the last frame is all a client can go by.
        let pins = a.kind == "chat_pinned" && b.kind == a.kind && a.about == b.about;
        if a.by != b.by && !born && !pins && !a.about.is_empty() && !b.about.is_empty() {
            self.hub.swap(n - 2, n - 1);
        }
    }

    fn sequence(&mut self, f: Frame) {
        let seq = self.ring.len() as u64 + 1;
        self.ring.push((seq, f.clone()));
        if let Some(c) = self.conn.as_mut().filter(|c| c.authed)
            && (f.topic.is_none() || f.topic == c.focus || f.topic == c.thread)
        {
            c.normal.push_back(Out::Sequenced(seq, f));
        } else if f.kind == "chat_message" && f.by == ME {
            self.silent.extend(f.topic);
        }
    }

    fn emit(&mut self, kind: &'static str, payload: Value, ch: i64, by: i64, about: &[i64]) {
        let dm = (self.world.channels.get(&ch)).is_some_and(|c| c.kind == Kind::Dm);
        let topic = (!dm).then_some(ch);
        let frame = Frame {
            kind,
            payload,
            topic,
            by,
            about: about.to_vec(),
        };
        if dm {
            self.sequence(frame);
        } else {
            self.hub.push_back(frame);
        }
    }

    fn reply(&mut self, kind: &str, payload: &Value, id: Option<&str>) {
        if let Some(c) = self.conn.as_mut().filter(|c| c.authed) {
            c.normal
                .push_back(Out::Plain(text(kind, payload, None, id)));
        }
    }

    fn refuse(&mut self, code: &str, id: Option<&str>) {
        let e = json!({"code": code, "message": "refused"});
        self.reply("error", &e, id);
    }

    fn low(&mut self, kind: &str, payload: &Value) {
        if let Some(c) = self.conn.as_mut().filter(|c| c.authed) {
            c.low.push_back(text(kind, payload, None, None));
        } else {
            self.silent.extend(payload["channel_id"].as_i64());
            self.follow_lost(payload["thread_id"].as_i64());
        }
    }

    // --- what the server does later by itself -----------------------------

    /// Runs what is due by now: mentions are counted after a moment, unread
    /// hints and thread changes are gathered for a second or two.
    pub fn timers(&mut self, now: Instant) {
        let due = |t: &Instant, ms| now.duration_since(*t) >= Duration::from_millis(ms);
        if self.mentions.iter().any(|(t, _, _)| due(t, 300)) {
            self.count_all_mentions();
        }
        if (self.hints.values()).any(|h| h.since.is_some_and(|t| due(&t, 1000))) {
            self.send_hints();
        }
        if self.threads.values().any(|t| due(t, 2000)) {
            self.send_threads();
        }
    }

    pub fn count_all_mentions(&mut self) {
        // They wait a moment: the messages themselves are on their way by
        // then.
        self.dispatch(usize::MAX);
        self.count_mentions(|_| true);
    }

    /// Counts the waiting mentions of the messages `which` picks.
    pub fn count_mentions(&mut self, which: impl Fn(i64) -> bool) {
        let mut raised = Vec::new();
        for (_, ch, id) in self.mentions.extract_if(.., |m| which(m.2)) {
            if let Some(c) = self.world.channel(ch)
                && c.msgs.contains_key(&id)
                && c.read < id
            {
                c.receipts.insert(id);
                raised.push(ch);
            }
        }
        raised.dedup();
        for ch in raised {
            self.send_mentions(ch);
        }
    }

    fn send_mentions(&mut self, ch: i64) {
        if let Some(c) = self.world.channels.get(&ch) {
            let total = json!({"channel_id": ch, "count": c.mentions()});
            self.low("mention_count", &total);
        }
    }

    pub fn send_hints(&mut self) {
        // The messages themselves are on their way by then.
        self.dispatch(usize::MAX);
        let mut out = Vec::new();
        for (ch, h) in std::mem::take(&mut self.hints) {
            let open = self
                .conn
                .as_ref()
                .is_none_or(|c| !c.authed || c.focus == Some(ch) || c.thread == Some(ch));
            let c = self.world.channels.get(&ch);
            let reads = c.is_some_and(|c| match c.kind {
                Kind::Text => true,
                Kind::Dm => false,
                Kind::Thread { .. } => c.followed,
            });
            if open || !reads || h.latest.1 == ME {
                continue;
            }
            let read = self.hint_read.get(&ch).copied().unwrap_or(0);
            self.hinted.insert(ch);
            self.untold.remove(&ch);
            let entry = |(id, by): (i64, i64), you: bool| {
                (id > read).then(|| {
                    json!({"channel_id": ch, "message_id": id, "author_id": by,
                           "mentions_you": you, "mentions_everyone": false})
                })
            };
            out.extend(h.mention.and_then(|m| entry(m, true)));
            if h.mention.is_none_or(|m| m.0 < h.latest.0) {
                out.extend(entry(h.latest, false));
            }
        }
        if !out.is_empty() {
            self.low("channel_activity", &json!({"channels": out}));
        }
    }

    /// A channel is on screen. A hint of it that still waits is left out,
    /// if it is open by then too (G-940).
    fn opened(&mut self, ch: Option<i64>) {
        let waits = ch.filter(|ch| self.hints.contains_key(ch));
        self.untold.extend(waits);
        if let Some(ch) = ch
            && self.hinted.remove(&ch)
        {
            self.silent.insert(ch);
        }
    }

    pub fn send_threads(&mut self) {
        for (id, _) in std::mem::take(&mut self.threads) {
            let Some(info) = self.world.thread_info(id) else {
                continue;
            };
            let parent = info["parent_id"].as_i64().unwrap();
            self.emit("thread_changed", json!({"thread": info}), parent, 0, &[]);
            if self.world.channels[&id].followed {
                let update = json!({"thread_id": id, "following": true, "thread": info});
                self.low("thread_follow_update", &update);
            }
        }
    }

    pub fn thread_moved(&mut self, id: i64) {
        self.threads.entry(id).or_insert_with(Instant::now);
    }

    // --- the history routes -----------------------------------------------

    pub fn call(&mut self, ask: Ask) -> oneshot::Receiver<Answer> {
        let (tx, rx) = oneshot::channel();
        self.asked += 1;
        self.calls.push(Call {
            ask,
            served: None,
            tx,
        });
        rx
    }

    /// Reads what call `i` asks for, as the database is now.
    pub fn serve(&mut self, i: usize) {
        self.calls.retain(|c| !c.tx.is_closed());
        let Some(call) = self.calls.get(i).filter(|c| c.served.is_none()) else {
            return;
        };
        let ask = call.ask;
        let w = &self.world;
        let page = match ask {
            Ask::Latest(ch) => w.page_before(ch, i64::MAX, PAGE),
            Ask::Before(ch, id) => w.page_before(ch, id, PAGE),
            Ask::After(ch, id) => w.page_after(ch, id),
            Ask::One(ch, id) => w.page_before(ch, id + 1, 1),
            Ask::Around(ch, id) => w.page_around(ch, id),
            Ask::Thread(id) => w.thread_info(id),
            Ask::Dms => Some(json!({"dm_channels": w.dm_channels()})),
            Ask::Pin(id, pinned) => {
                let there = w.find(id).map(|_| Value::Null);
                self.pin(id, ME, pinned);
                there
            }
        };
        self.calls[i].served = Some(page.ok_or(404));
    }

    /// Whether `ch` is open, and the client did not say anything else yet.
    fn stays_open(&self, ch: i64) -> bool {
        self.conn.as_ref().is_some_and(|c| {
            (c.focus == Some(ch) || c.thread == Some(ch))
                && !c.uplink.iter().any(|f| f.contains("_focus"))
        })
    }

    /// Answers call `i`, with an error when `fail`.
    pub fn answer(&mut self, i: usize, fail: bool) {
        self.serve(i);
        if i < self.calls.len() {
            let call = self.calls.swap_remove(i);
            let answer = call.served.filter(|_| !fail).unwrap_or(Err(503));
            let read = answer.is_ok();
            if call.tx.send(answer).is_ok()
                && read
                && let Ask::Latest(ch) | Ask::After(ch, _) = call.ask
                && self.stays_open(ch)
            {
                self.untold.remove(&ch);
            }
        }
    }

    pub fn answer_all(&mut self) {
        for i in (0..self.calls.len()).rev() {
            self.answer(i, false);
        }
    }
}
