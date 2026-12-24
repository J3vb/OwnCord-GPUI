//! The scripted fake OwnCord server (section 12 session suite).
//!
//! It speaks enough of the protocol at the pinned commit for the tests: auth
//! with replay tiers (`buffer` from a 1,000-event ring, `none` with a
//! `ready`), `SERVER_BUSY`, `SESSION_REPLACED` for the same device session,
//! `cseq`, `ping`/`pong`, `channel_focus` topic delivery, `chat_send` with
//! `client_message_id` receipts, edits and deletes, `server_restart`, and
//! one call per account across devices (`voice_join` moves the call and
//! the old device gets `voice_disconnected`). Tests script faults: cuts,
//! half-open sockets, busy refusals, cuts in the middle of a replay, `cseq`
//! gaps, a restart with a lower seq.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use owncord_core::{ApiError, DmPrivacy};
use serde_json::Value;
use tokio::sync::{Notify, mpsc};
use tokio::task::JoinSet;

use crate::shape::Shapes;

mod actions;
mod auth;
mod calls;
mod channels;
mod chat;
mod conn;
mod device;
mod dms;
mod forums;
mod groups;
mod history;
mod inject;
mod lists;
mod pins;
mod populate;
mod privacy;
mod profile;
mod requests;
mod rows;
mod script;
mod search;
mod threads;
mod uploads;
mod voice;
mod watch;
mod wire;

pub use conn::{Out, ServerConn};
pub use device::VirtualDevice;
pub use script::Script;
pub use search::FakeSearch;
pub use uploads::UploadFault;

use conn::serve;
use dms::{FakeDms, dm_summary};
use wire::frame;

/// Events kept for replay (the server's in-memory ring).
pub const RING: usize = 1_000;
/// Messages in a window read around one message, as the client asks.
pub const AROUND_PAGE: usize = 100;
/// Frames queued to one connection before the server drops it (the real
/// server buffers 256; the fake is roomier so tests control drops).
const CONN_QUEUE: usize = 8_192;
/// Messages per history page (the server's largest page).
pub const HISTORY_PAGE: usize = 100;
/// The reason text of a moved call (protocol.md "Connection model").
pub const MOVED: &str = "Call moved to another device";

#[derive(Debug, Clone)]
struct Account {
    id: i64,
    name: String,
}

#[derive(Debug)]
struct Conn {
    tx: mpsc::Sender<Out>,
    account: Option<Account>,
    token: Option<String>,
    /// The status this connection shows for its account.
    status: String,
    focus: Option<i64>,
    cseq: u64,
    call: Option<i64>,
    cut_after: Option<usize>,
}

#[derive(Debug)]
struct State {
    seq: u64,
    ring: VecDeque<(u64, String, Value)>,
    channels: Vec<Value>,
    messages: BTreeMap<i64, BTreeMap<i64, Value>>,
    next_msg: i64,
    accounts: HashMap<String, Account>,
    conns: BTreeMap<u64, Conn>,
    next_conn: u64,
    receipts: HashMap<(i64, String), (i64, String)>,
    script: Script,
    log: Vec<(Option<String>, Value)>,
    held_tokens: Vec<(u64, String)>,
    /// `ready` frames held back, and whether they are wrong on purpose.
    held_ready: Vec<(u64, String, bool)>,
    held_joins: Vec<(u64, Value, Option<String>)>,
    auths: u64,
    /// The last accepted `presence_update` per user (one per 10 s).
    presence_at: HashMap<i64, tokio::time::Instant>,
    /// The status stored per user, when not Online.
    statuses: HashMap<i64, String>,
    /// The status lines, of the users who have one.
    status_lines: HashMap<i64, String>,
    /// When each user's `chat_send`s of the last second came (10 a second).
    sends_at: HashMap<i64, VecDeque<tokio::time::Instant>>,
    /// Each user's last new message per slow-mode channel.
    slow_at: HashMap<(i64, i64), tokio::time::Instant>,
    /// Open DM summaries by channel id (one viewer's seat; every account
    /// sees the same list).
    /// The shapes of the REST replies given, by route.
    replies: Shapes,
    dms: BTreeMap<i64, Value>,
    /// The next DM channel id.
    next_dm: i64,
    /// DM list reads still to answer with a 503.
    dm_list_failures: u32,
    /// Group DMs by channel id (they share `next_dm` with the 1:1 DMs).
    groups: BTreeMap<i64, groups::Group>,
    /// Summary-bearing group routes still to answer with a 204.
    group_204: u32,
    /// Group route replies waiting on the hold.
    group_waiting: u32,
    /// DM message requests by id.
    dm_requests: BTreeMap<i64, requests::Request>,
    /// The next request id.
    next_request: i64,
    /// Inbox reads still to park on the hold.
    request_hold: u32,
    /// How many of the next inbox reads fail.
    request_fail: u32,
    /// Inbox reads parked on the hold now.
    request_parked: u32,
    /// Inbox reads so far.
    request_reads: u32,
    /// Decision calls so far, as `action id`.
    request_calls: Vec<String>,
    /// Decisions made over REST send no frame to the caller's connections.
    request_frames_off: bool,
    /// Every search request's path, in order.
    searches: Vec<String>,
    /// Every accepted profile save's request body, in order.
    profile_saves: Vec<Value>,
    /// The next profile saves to refuse: HTTP status and error code.
    profile_failures: VecDeque<(u16, Option<owncord_proto::RestErrorCode>)>,
    /// Each user's stored profile text: display name, about, banner colour.
    profiles: HashMap<i64, Value>,
    /// The signed-in user's stored DM switches (one viewer's seat, like
    /// `dms`); both on until set.
    dm_privacy: DmPrivacy,
    /// The blocked user ids, in the order the server lists them.
    blocked: Vec<i64>,
    /// How many block list reads to park, and how many are parked.
    block_hold: u32,
    block_parked: u32,
    /// The viewer's own notes, by the user they are about, and the HTTP
    /// statuses of the next note calls to refuse.
    notes: BTreeMap<i64, String>,
    note_failures: VecDeque<u16>,
    /// The next privacy calls (any) to refuse: HTTP status and
    /// error code.
    privacy_failures: VecDeque<(u16, Option<owncord_proto::RestErrorCode>)>,
    /// Every privacy call that reached the store, as `METHOD path`.
    privacy_calls: Vec<String>,
    /// Reactions per message: each emoji with the users who chose it.
    reactions: BTreeMap<i64, Vec<(String, std::collections::BTreeSet<i64>)>>,
    /// Every around read (channel, message), in order.
    arounds: Vec<(i64, i64)>,
    /// Threads by id (`ThreadInfo` as the server writes it).
    threads: BTreeMap<i64, Value>,
    next_thread: i64,
    follows: threads::Follows,
    /// Sidebar pins per user.
    pins: pins::Pins,
    /// The custom emoji `GET /emoji` answers with.
    emoji: Vec<Value>,
    /// The stickers `GET /stickers` answers with.
    stickers: Vec<Value>,
    /// What [`FakeServer::populate`] added.
    population: populate::Population,
    /// Emoji list reads so far.
    emoji_reads: u32,
    /// The last accepted `call_ring` per user.
    rings_at: HashMap<i64, tokio::time::Instant>,
    /// Calls whose connection dropped, by device token
    /// ([`Script::cut_at_join`]).
    parked: HashMap<String, i64>,
    /// What moderators did, by user.
    moderated: HashMap<i64, calls::Moderated>,
    /// The running voice channel sessions by channel id.
    voice_sessions: BTreeMap<i64, Value>,
    /// The `rev` of the last voice channel session frame.
    voice_rev: u64,
    uploads: uploads::Uploads,
    channel_calls: channels::ChannelCalls,
}

#[derive(Debug)]
struct Inner {
    st: Mutex<State>,
    tasks: Mutex<JoinSet<()>>,
    changed: Notify,
    /// `true` while group route replies are held.
    gate: tokio::sync::watch::Sender<bool>,
    /// `true` while inbox reads are held.
    request_gate: tokio::sync::watch::Sender<bool>,
    /// True while parked block list reads must wait.
    block_gate: tokio::sync::watch::Sender<bool>,
    /// Counts the releases of held uploads.
    upload_gate: tokio::sync::watch::Sender<u64>,
}

/// The fake server. Cheap to clone; tasks end when the last clone drops.
#[derive(Debug, Clone)]
pub struct FakeServer {
    inner: Arc<Inner>,
}

impl Default for FakeServer {
    fn default() -> Self {
        Self::new()
    }
}

impl FakeServer {
    /// A server with channels 1 `general`, 2 `random` (text) and 10 `Voice`.
    pub fn new() -> Self {
        let channels = vec![
            rows::channel(1, "general", "text", 0),
            rows::channel(2, "random", "text", 1),
            rows::channel(10, "Voice", "voice", 2),
        ];
        Self {
            inner: Arc::new(Inner {
                st: Mutex::new(State {
                    seq: 0,
                    ring: VecDeque::new(),
                    channels,
                    messages: BTreeMap::new(),
                    next_msg: 1,
                    accounts: HashMap::new(),
                    conns: BTreeMap::new(),
                    next_conn: 1,
                    receipts: HashMap::new(),
                    script: Script::default(),
                    log: Vec::new(),
                    held_tokens: Vec::new(),
                    held_ready: Vec::new(),
                    held_joins: Vec::new(),
                    auths: 0,
                    presence_at: HashMap::new(),
                    statuses: HashMap::new(),
                    status_lines: HashMap::new(),
                    sends_at: HashMap::new(),
                    slow_at: HashMap::new(),
                    replies: Shapes::default(),
                    dms: BTreeMap::new(),
                    next_dm: 1_000,
                    dm_list_failures: 0,
                    groups: BTreeMap::new(),
                    group_204: 0,
                    group_waiting: 0,
                    dm_requests: BTreeMap::new(),
                    next_request: 5_000,
                    request_hold: 0,
                    request_fail: 0,
                    request_parked: 0,
                    request_reads: 0,
                    request_calls: Vec::new(),
                    request_frames_off: false,
                    searches: Vec::new(),
                    profile_saves: Vec::new(),
                    profile_failures: VecDeque::new(),
                    profiles: HashMap::new(),
                    dm_privacy: DmPrivacy {
                        allow_member_dms: true,
                        message_requests: true,
                    },
                    blocked: Vec::new(),
                    block_hold: 0,
                    block_parked: 0,
                    notes: BTreeMap::new(),
                    note_failures: VecDeque::new(),
                    privacy_failures: VecDeque::new(),
                    privacy_calls: Vec::new(),
                    reactions: BTreeMap::new(),
                    arounds: Vec::new(),
                    threads: BTreeMap::new(),
                    next_thread: 9_000,
                    follows: threads::Follows::new(),
                    pins: pins::Pins::default(),
                    emoji: Vec::new(),
                    stickers: Vec::new(),
                    population: populate::Population::default(),
                    emoji_reads: 0,
                    rings_at: HashMap::new(),
                    parked: HashMap::new(),
                    moderated: HashMap::new(),
                    voice_sessions: BTreeMap::new(),
                    voice_rev: 0,
                    uploads: uploads::Uploads::default(),
                    channel_calls: channels::ChannelCalls::default(),
                }),
                tasks: Mutex::new(JoinSet::new()),
                changed: Notify::new(),
                gate: tokio::sync::watch::channel(false).0,
                request_gate: tokio::sync::watch::channel(false).0,
                block_gate: tokio::sync::watch::channel(false).0,
                upload_gate: tokio::sync::watch::channel(0).0,
            }),
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.inner.st.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Answers a REST route as the client reads it, and keeps the shape for
    /// [`FakeServer::reply_shapes`].
    fn reply<T: serde::de::DeserializeOwned>(
        &self,
        route: &str,
        body: Value,
    ) -> Result<T, ApiError> {
        self.lock().replies.observe(route, &body);
        serde_json::from_value(body).map_err(|_| ApiError::BadReply)
    }

    /// The shapes of the REST replies given so far.
    pub fn reply_shapes(&self) -> Shapes {
        self.lock().replies.clone()
    }

    fn touched(&self) {
        self.inner.changed.notify_waiters();
    }

    /// Adds an account reachable with `token` (one token per device session).
    pub fn add_account(&self, token: &str, user_id: i64, name: &str) {
        self.lock().accounts.insert(
            token.to_owned(),
            Account {
                id: user_id,
                name: name.to_owned(),
            },
        );
    }

    /// Changes the script.
    pub fn script(&self, f: impl FnOnce(&mut Script)) {
        f(&mut self.lock().script);
    }

    /// Accepts a socket and serves it on a server task.
    pub fn attach(&self, conn: ServerConn) {
        let (tx, rx) = mpsc::channel(CONN_QUEUE);
        let id = {
            let mut st = self.lock();
            let id = st.next_conn;
            st.next_conn += 1;
            st.conns.insert(
                id,
                Conn {
                    tx,
                    account: None,
                    token: None,
                    status: String::new(),
                    focus: None,
                    cseq: 0,
                    call: None,
                    cut_after: None,
                },
            );
            id
        };
        let server = self.clone();
        self.inner
            .tasks
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .spawn(serve(server, id, conn, rx));
        self.touched();
    }

    /// The server process restarts: every connection drops, the replay ring
    /// and voice state are gone, and the seq counter starts at `seq`.
    pub fn restart_process(&self, seq: u64) {
        let mut st = self.lock();
        st.ring.clear();
        st.seq = seq;
        for c in st.conns.values_mut() {
            let _ = c.tx.try_send(Out::Cut);
        }
        st.conns.clear();
        drop(st);
        self.touched();
    }

    /// Drops every connection without a close frame (a network cut).
    pub fn cut_all(&self) {
        let mut st = self.lock();
        for c in st.conns.values() {
            let _ = c.tx.try_send(Out::Cut);
        }
        st.conns.clear();
        drop(st);
        self.touched();
    }

    /// Drops the connections of one device token without a close frame.
    pub fn cut_token(&self, token: &str) {
        let mut st = self.lock();
        let ids: Vec<u64> = st
            .conns
            .iter()
            .filter(|(_, c)| c.token.as_deref() == Some(token))
            .map(|(id, _)| *id)
            .collect();
        for id in ids {
            if let Some(c) = st.conns.remove(&id) {
                let _ = c.tx.try_send(Out::Cut);
            }
        }
        drop(st);
        self.touched();
    }

    /// Every connection stops reading and writing but stays open
    /// (half-open, as after a NAT drop or a suspend).
    pub fn freeze_all(&self) {
        let st = self.lock();
        for c in st.conns.values() {
            let _ = c.tx.try_send(Out::Freeze);
        }
        drop(st);
        self.touched();
    }
}

impl State {
    fn handle(&mut self, conn: u64, f: &Value) {
        let kind = f["type"].as_str().unwrap_or_default();
        let p = &f["payload"];
        let id = f["id"].as_str();
        let authed = self.conns.get(&conn).is_some_and(|c| c.account.is_some());
        if kind == "auth" {
            self.auth(conn, p);
            return;
        }
        if !authed {
            return;
        }
        match kind {
            "ping" => self.push(conn, frame("pong", Value::Null, None, None, None)),
            "channel_focus" => {
                if let Some(c) = self.conns.get_mut(&conn) {
                    c.focus = p["channel_id"].as_i64();
                }
            }
            "chat_send" => self.chat_send(conn, p, id),
            "chat_edit" => self.chat_edit(conn, p, id),
            "mark_read" => self.mark_read(conn, p),
            "mark_unread" => self.mark_unread(conn, p, id),
            "chat_delete" => self.chat_delete(conn, p, id),
            "reaction_add" => self.reaction(conn, p, id, true),
            "reaction_remove" => self.reaction(conn, p, id, false),
            "forum_post_create" => self.forum_post_create(conn, p, id),
            "thread_create" => self.thread_create(conn, p, id),
            "thread_update" => self.thread_update(conn, p, id),
            "thread_delete" => self.thread_delete(conn, p, id),
            "thread_follow" => self.thread_follow(conn, p, id),
            "sidebar_pin" => self.sidebar_pin(conn, p, id),
            "voice_join" if self.script.hold_voice_joins => {
                self.held_joins
                    .push((conn, p.clone(), id.map(str::to_owned)));
            }
            "voice_join" => self.voice_join(conn, p, id),
            "voice_leave" => self.voice_leave(conn),
            "voice_token_refresh" => self.voice_token_refresh(conn),
            "voice_mod_mute" | "voice_mod_deafen" | "voice_mod_move" | "voice_mod_kick" => {
                self.voice_moderate(kind, conn, p, id);
            }
            "voice_status_set" => self.voice_status_set(conn, p, id),
            "call_ring" => self.call_ring(conn, p, id),
            "call_decline" => self.call_decline(conn, p, id),
            "presence_update" => self.presence_update(conn, p, id),
            _ => {}
        }
    }
}
