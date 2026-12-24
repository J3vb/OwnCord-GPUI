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
use std::time::Duration;

use owncord_core::connection::BoxFuture;
use owncord_core::{
    ApiError, AssetSource, DmPrivacy, DmSource, HistoryQuery, HistorySource, PrivacySource,
    ProfileEdit, ProfileSource, SearchRequest, SearchSort, SearchSource,
};
use owncord_proto::payloads::{AroundPage, MessagePage, SearchPage, WireEmoji, WireSticker};
use owncord_proto::{ChannelId, MessageId, UserId};
use owncord_transport::test_support::ServerWs;
use serde_json::{Value, json};
use tokio::sync::{Notify, mpsc};
use tokio::task::JoinSet;

use crate::mem::{MemFrame, MemServerEnd};
use crate::shape::Shapes;

mod actions;
mod calls;
mod channels;
mod forums;
mod groups;
mod pins;
mod populate;
mod requests;
mod rows;
mod threads;
mod uploads;

pub use uploads::UploadFault;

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

/// One accepted socket.
#[derive(Debug)]
pub enum ServerConn {
    /// In memory.
    Mem(MemServerEnd),
    /// Over local TLS.
    Tls(Box<ServerWs>),
}

/// What the server tells one connection task.
#[derive(Debug)]
pub enum Out {
    /// A text frame.
    Text(String),
    /// Drop the connection without a close frame.
    Cut,
    /// Send a close frame with this code.
    Close(u16),
    /// Stop reading and writing (a half-open connection) until cut.
    Freeze,
}

/// Faults and switches the next connections follow.
#[derive(Debug, Default, Clone)]
pub struct Script {
    /// Refuse this many auths with `SERVER_BUSY`.
    pub busy: u32,
    /// `retry_after_ms` of each refusal.
    pub busy_ms: u64,
    /// Refuse the next auth with `invalid token`.
    pub reject_auth: bool,
    /// Cut the next authenticated connection after it was sent this many
    /// frames (counting `auth_ok`).
    pub cut_after_frames: Option<usize>,
    /// Answer the next resume with a full `ready` instead of a replay.
    pub force_full: bool,
    /// Skip one `cseq` value on the next sequenced frame, as the server does
    /// after losing a frame; the next resume then gets the full `ready`.
    pub skip_cseq: bool,
    /// Do not answer `chat_send` with `chat_send_ok` (broadcast still goes).
    pub drop_send_ok: bool,
    /// Store the next `chat_send` and cut its connection before anything
    /// about it goes out.
    pub cut_before_ack: bool,
    /// Swallow `chat_send` entirely (no store, no ack).
    pub swallow_sends: bool,
    /// Replay voice changes last, under their own `seq`, as the server does
    /// for a voice room the user cannot read.
    pub voice_replayed_last: bool,
    /// Refuse every `chat_send` with this error code (nothing is stored).
    pub refuse_sends: Option<&'static str>,
    /// Refuse every `presence_update` that sets a custom status with this
    /// error code.
    pub refuse_status: Option<&'static str>,
    /// Refuse the next auth with `protocol_epoch_unsupported`.
    pub refuse_epoch: bool,
    /// Answer the next resume from the buffer even when it asks for
    /// `full_state`.
    pub ignore_full_state: bool,
    /// Replace these keys of the next `auth_ok` (a server this build does
    /// not fully understand).
    pub auth_ok_patch: Option<Value>,
    /// Replace these keys of the next `ready`s, one entry each.
    pub ready_patches: VecDeque<Value>,
    /// Hold each `ready` until [`FakeServer::release_ready`].
    pub hold_ready: bool,
    /// The patches above are wrong on purpose: patched frames go out without
    /// the check against the real server's shapes.
    pub patches_are_wrong: bool,
    /// Hold `voice_token` replies until
    /// [`FakeServer::release_voice_tokens`] (a token in flight).
    pub hold_voice_tokens: bool,
    /// `voice_join` frames wait for [`TestServer::release_voice_joins`].
    pub hold_voice_joins: bool,
    /// Join-to-create hubs: a `voice_join` of the hub seats nobody and is
    /// answered with `voice_moved` (reason `temp_room`) naming the room.
    pub join_to_create: Vec<(i64, i64)>,
    /// Refuse a `voice_join` of these channels with this error code; the
    /// user's current call is untouched.
    pub refuse_joins: Vec<(i64, &'static str)>,
    /// Voice channels with a password: a `voice_join` needs it.
    pub voice_passwords: Vec<(i64, &'static str)>,
    /// Swallow `voice_join` entirely (no seat, no answer).
    pub swallow_joins: bool,
    /// End a call without the `voice_leave` broadcast, as if it is late.
    pub silent_leaves: bool,
    /// Refuse a `call_ring` in these DMs with this error code.
    pub refuse_rings: Vec<(i64, &'static str)>,
    /// Refuse every voice moderation command with this error code.
    pub refuse_moderation: Option<&'static str>,
    /// The person to move is reconnecting: they are taken out of voice and
    /// the move is refused.
    pub movers_reconnect: bool,
    /// Keep a session per server voice channel in use, started at this
    /// server time (`None`: a server without them).
    pub voice_sessions_from_ms: Option<i64>,
    /// `voice_config.bitrate` sent to a joiner (`None`: no `voice_config`).
    pub voice_bitrate: Option<u32>,
    /// Answer the next search with this HTTP status instead of results.
    pub search_status: Option<u16>,
    /// Refuse every `reaction_add` with `REACTION_LIMIT`.
    pub refuse_reactions: bool,
    /// Accept this many more reaction frames, then refuse each with
    /// `RATE_LIMITED` (`None`: no limit).
    pub reaction_budget: Option<usize>,
}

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

fn frame(
    kind: &str,
    payload: Value,
    seq: Option<u64>,
    cseq: Option<u64>,
    id: Option<&str>,
) -> String {
    let mut f = json!({ "type": kind, "payload": payload });
    if let Some(s) = seq {
        f["seq"] = json!(s);
    }
    if let Some(c) = cseq {
        f["cseq"] = json!(c);
    }
    if let Some(i) = id {
        f["id"] = json!(i);
    }
    f.to_string()
}

/// `payload` with the keys of `patch` replaced.
fn patched(mut payload: Value, patch: Option<Value>) -> Value {
    if let Some(Value::Object(patch)) = patch {
        for (k, v) in patch {
            payload[k] = v;
        }
    }
    payload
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

    /// A device of the same account that the test drives directly (the
    /// "other client" of edge case 2). It is authenticated at once.
    pub fn virtual_device(&self, token: &str) -> VirtualDevice {
        let (tx, rx) = mpsc::channel(CONN_QUEUE);
        let mut st = self.lock();
        let account = st.accounts.get(token).cloned();
        let id = st.next_conn;
        st.next_conn += 1;
        st.conns.insert(
            id,
            Conn {
                tx,
                account,
                token: Some(token.to_owned()),
                status: "online".to_owned(),
                focus: None,
                cseq: 0,
                call: None,
                cut_after: None,
            },
        );
        drop(st);
        self.touched();
        VirtualDevice {
            server: self.clone(),
            id,
            rx,
        }
    }

    // ----- inspection ------------------------------------------------------

    /// Authenticated connections.
    pub fn authed(&self) -> usize {
        self.lock()
            .conns
            .values()
            .filter(|c| c.account.is_some())
            .count()
    }

    /// `auth` frames received so far.
    pub fn auth_count(&self) -> u64 {
        self.lock().auths
    }

    /// Every client frame of type `kind`, in arrival order.
    pub fn client_frames(&self, kind: &str) -> Vec<Value> {
        self.lock()
            .log
            .iter()
            .filter(|(_, f)| f["type"] == kind)
            .map(|(_, f)| f.clone())
            .collect()
    }

    /// Client frames of type `kind` sent with device token `token`.
    pub fn client_frames_of(&self, token: &str, kind: &str) -> Vec<Value> {
        self.lock()
            .log
            .iter()
            .filter(|(t, f)| t.as_deref() == Some(token) && f["type"] == kind)
            .map(|(_, f)| f.clone())
            .collect()
    }

    /// Client frames of any of `kinds` sent with device token `token`, in
    /// arrival order.
    pub fn client_frames_of_any(&self, token: &str, kinds: &[&str]) -> Vec<Value> {
        self.lock()
            .log
            .iter()
            .filter(|(t, f)| t.as_deref() == Some(token) && kinds.iter().any(|k| f["type"] == *k))
            .map(|(_, f)| f.clone())
            .collect()
    }

    /// Sends the `ready` frames held back by [`Script::hold_ready`], and
    /// stops holding.
    pub fn release_ready(&self) {
        let mut st = self.lock();
        st.script.hold_ready = false;
        for (conn, text, wrong) in std::mem::take(&mut st.held_ready) {
            st.push_patched(conn, text, wrong);
        }
        drop(st);
        self.touched();
    }

    /// Sends the `voice_token` replies held back by
    /// [`Script::hold_voice_tokens`].
    pub fn release_voice_tokens(&self) {
        let mut st = self.lock();
        let held = std::mem::take(&mut st.held_tokens);
        for (conn, text) in held {
            st.push(conn, text);
        }
        drop(st);
        self.touched();
    }

    /// Answers the joins held back by [`Script::hold_voice_joins`], in
    /// order, and stops holding.
    pub fn release_voice_joins(&self) {
        let mut st = self.lock();
        st.script.hold_voice_joins = false;
        let held = std::mem::take(&mut st.held_joins);
        for (conn, p, id) in held {
            st.voice_join(conn, &p, id.as_deref());
        }
        drop(st);
        self.touched();
    }

    /// The server's current seq.
    pub fn seq(&self) -> u64 {
        self.lock().seq
    }

    /// Stored message ids of `channel`, ascending.
    pub fn message_ids(&self, channel: i64) -> Vec<i64> {
        self.lock()
            .messages
            .get(&channel)
            .map(|m| m.keys().copied().collect())
            .unwrap_or_default()
    }

    /// Which channel the call held by a connection of device `token` is in.
    pub fn call_of_token(&self, token: &str) -> Option<i64> {
        self.lock()
            .conns
            .values()
            .filter(|c| c.token.as_deref() == Some(token))
            .find_map(|c| c.call)
    }

    /// Which channel the account's call is in on connection `conn`.
    pub fn call_of(&self, conn: u64) -> Option<i64> {
        self.lock().conns.get(&conn).and_then(|c| c.call)
    }

    /// Waits until `pred` holds (re-checked on every server change and at
    /// least every 10 ms of tokio time).
    pub async fn wait_until(&self, mut pred: impl FnMut(&FakeServer) -> bool) {
        loop {
            let notified = self.inner.changed.notified();
            if pred(self) {
                return;
            }
            let _ = tokio::time::timeout(Duration::from_millis(10), notified).await;
        }
    }

    // ----- scripted events --------------------------------------------------

    /// Another user posts in `channel`; returns the message id.
    pub fn post(&self, channel: i64, author: i64, text: &str) -> i64 {
        let mut st = self.lock();
        let id = st.next_msg;
        st.next_msg += 1;
        let msg = rows::message(id, channel, author, &format!("user{author}"), text);
        st.messages
            .entry(channel)
            .or_default()
            .insert(id, msg.clone());
        st.broadcast("chat_message", msg, Some(channel));
        drop(st);
        self.touched();
        id
    }

    /// Another user's message that no connection hears of: only a read of
    /// the channel returns it.
    pub fn post_unheard(&self, channel: i64, author: i64, text: &str) -> i64 {
        let mut st = self.lock();
        let id = st.next_msg;
        st.next_msg += 1;
        let msg = rows::message(id, channel, author, &format!("user{author}"), text);
        st.messages.entry(channel).or_default().insert(id, msg);
        drop(st);
        self.touched();
        id
    }

    /// Deletes a message.
    pub fn delete(&self, channel: i64, id: i64) {
        let mut st = self.lock();
        if let Some(m) = st.messages.get_mut(&channel) {
            m.remove(&id);
        }
        st.broadcast(
            "chat_deleted",
            json!({"message_id": id, "channel_id": channel}),
            Some(channel),
        );
        drop(st);
        self.touched();
    }

    /// Broadcasts `server_restart`.
    pub fn restart_notice(&self, delay_seconds: u32, spread_ms: u32) {
        let mut st = self.lock();
        st.broadcast(
            "server_restart",
            json!({"reason": "update", "delay_seconds": delay_seconds, "reconnect_spread_ms": spread_ms}),
            None,
        );
        drop(st);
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

    /// Sends raw text to the connections of one device token.
    ///
    /// # Panics
    ///
    /// When it is a frame in a shape the real server does not send.
    pub fn inject_to(&self, token: &str, text: &str) {
        check_text(text);
        self.inject_wrong_to(token, text);
    }

    /// [`FakeServer::inject_to`] for a frame that is wrong on purpose.
    pub fn inject_wrong_to(&self, token: &str, text: &str) {
        let mut st = self.lock();
        let ids: Vec<u64> = st
            .conns
            .iter()
            .filter(|(_, c)| c.account.is_some() && c.token.as_deref() == Some(token))
            .map(|(id, _)| *id)
            .collect();
        for id in ids {
            st.send_text(id, text.to_owned());
        }
        drop(st);
        self.touched();
    }

    /// `user` chose `status` on another device.
    pub fn choose_status(&self, user: i64, status: &str) {
        self.lock().set_status(user, None, status, None);
        self.touched();
    }

    /// Spends `user`'s `presence_update` budget, as another of their
    /// clients would.
    pub fn spend_presence_budget(&self, user: i64) {
        self.lock()
            .presence_at
            .insert(user, tokio::time::Instant::now());
    }

    /// Sends raw text to every authenticated connection.
    ///
    /// # Panics
    ///
    /// When it is a frame in a shape the real server does not send.
    pub fn inject(&self, text: &str) {
        check_text(text);
        self.inject_wrong(text);
    }

    /// [`FakeServer::inject`] for a frame that is wrong on purpose.
    pub fn inject_wrong(&self, text: &str) {
        let mut st = self.lock();
        let ids: Vec<u64> = st
            .conns
            .iter()
            .filter(|(_, c)| c.account.is_some())
            .map(|(id, _)| *id)
            .collect();
        for id in ids {
            st.send_text(id, text.to_owned());
        }
        drop(st);
        self.touched();
    }

    /// Broadcasts a sequenced frame of any type to every authenticated
    /// connection (stored in the ring).
    ///
    /// # Panics
    ///
    /// When the payload is in a shape the real server does not send.
    pub fn broadcast(&self, kind: &str, payload: Value) {
        self.lock().broadcast(kind, payload, None);
        self.touched();
    }

    /// [`FakeServer::broadcast`] for a payload that is wrong on purpose.
    pub fn broadcast_wrong(&self, kind: &str, payload: Value) {
        self.lock().store_and_send(kind, payload, None);
        self.touched();
    }

    /// Adds an open 1:1 DM with `user` (in the next `ready` and `GET /dms`);
    /// returns its channel id. Not announced: see [`FakeServer::announce_dm`].
    pub fn add_dm(&self, user: i64, unread: u32) -> i64 {
        let mut st = self.lock();
        let id = st.next_dm;
        st.next_dm += 1;
        st.dms.insert(id, dm_summary(id, user, unread));
        id
    }

    /// The custom emoji and stickers the list routes answer with (not
    /// announced: broadcast an `emoji_update` for that).
    pub fn set_assets(&self, emoji: Vec<Value>, stickers: Vec<Value>) {
        let mut st = self.lock();
        st.emoji = emoji;
        st.stickers = stickers;
    }

    /// How many times the emoji list was read.
    pub fn emoji_reads(&self) -> u32 {
        self.lock().emoji_reads
    }

    /// The emoji and sticker list routes over the held lists.
    pub fn assets(&self) -> Arc<dyn AssetSource> {
        Arc::new(FakeAssets {
            server: self.clone(),
        })
    }

    /// Answers the next `times` DM list reads with a 503.
    pub fn fail_dm_list(&self, times: u32) {
        self.lock().dm_list_failures = times;
    }

    /// Forgets a held DM without telling anyone (closed on another device
    /// while this one was away).
    pub fn drop_dm(&self, channel: i64) {
        self.lock().dms.remove(&channel);
    }

    /// Changes fields of a channel, as the next `ready` lists it.
    pub fn patch_channel(&self, channel: i64, patch: &Value) {
        let mut st = self.lock();
        let row = st.channels.iter_mut().find(|c| c["id"] == channel);
        if let (Some(row), Some(patch)) = (row, patch.as_object()) {
            for (k, v) in patch {
                row[k] = v.clone();
            }
        }
    }

    /// Sends `dm_channel_open` for a held DM to every authenticated
    /// connection (unsequenced, as the server does).
    pub fn announce_dm(&self, channel: i64) {
        let summary = self.lock().dms.get(&channel).cloned();
        if let Some(s) = summary {
            self.inject(&frame("dm_channel_open", s, None, None, None));
        }
    }

    /// Another user posts in a DM: every authenticated connection gets it,
    /// whatever it focuses (DM events reach participants). Returns the id.
    pub fn post_dm(&self, channel: i64, author: i64, text: &str) -> i64 {
        let mut st = self.lock();
        let id = st.next_msg;
        st.next_msg += 1;
        let msg = rows::message(id, channel, author, &format!("user{author}"), text);
        st.messages
            .entry(channel)
            .or_default()
            .insert(id, msg.clone());
        if let Some(dm) = st.dms.get_mut(&channel) {
            dm["last_message_id"] = json!(id);
            dm["last_message"] = json!(text);
            dm["last_message_at"] = json!(rows::WRITTEN);
        }
        st.broadcast("chat_message", msg, None);
        drop(st);
        self.touched();
        id
    }

    /// The DM routes, served from the held summaries.
    pub fn dms(&self) -> Arc<dyn DmSource> {
        Arc::new(FakeDms {
            server: self.clone(),
            viewer: None,
        })
    }

    /// History for revalidation, served from the store, as nobody in
    /// particular sees it (no reaction is `me`).
    pub fn history(&self) -> Arc<dyn HistorySource> {
        Arc::new(FakeHistory {
            server: self.clone(),
            viewer: None,
        })
    }

    /// History as user `viewer` reads it (`me` on their reactions).
    pub fn history_for(&self, viewer: i64) -> Arc<dyn HistorySource> {
        Arc::new(FakeHistory {
            server: self.clone(),
            viewer: Some(viewer),
        })
    }

    /// Message search over the store (see [`FakeSearch`]).
    pub fn search(&self) -> Arc<dyn SearchSource> {
        Arc::new(FakeSearch {
            server: self.clone(),
        })
    }

    /// Every around read (channel, message) so far.
    pub fn arounds(&self) -> Vec<(i64, i64)> {
        self.lock().arounds.clone()
    }

    /// The profile route (`PATCH /api/v1/users/me`): checks the body as the
    /// server does, stores it and broadcasts the user's full `user_update`.
    pub fn profile(&self) -> Arc<dyn ProfileSource> {
        Arc::new(FakeProfile {
            server: self.clone(),
        })
    }

    /// Refuses the next profile save with `status` and error `code`.
    pub fn fail_next_profile(&self, status: u16, code: Option<owncord_proto::RestErrorCode>) {
        self.lock().profile_failures.push_back((status, code));
    }

    /// The viewer's stored note about `user`, empty for none.
    pub fn stored_note(&self, user: i64) -> String {
        self.lock().notes.get(&user).cloned().unwrap_or_default()
    }

    /// Refuses the next note call with `status`.
    pub fn fail_next_note(&self, status: u16) {
        self.lock().note_failures.push_back(status);
    }

    /// The privacy routes (`/users/me/privacy`, `/blocks`) over the
    /// server's one-seat store.
    pub fn privacy(&self) -> Arc<dyn PrivacySource> {
        Arc::new(FakePrivacy {
            server: self.clone(),
        })
    }

    /// Refuses the next privacy call (any of the four) with `status` and
    /// error `code`.
    pub fn fail_next_privacy(&self, status: u16, code: Option<owncord_proto::RestErrorCode>) {
        self.lock().privacy_failures.push_back((status, code));
    }

    /// The stored DM switches.
    pub fn stored_dm_privacy(&self) -> DmPrivacy {
        self.lock().dm_privacy
    }

    /// Replaces the blocked users.
    pub fn set_blocked(&self, users: &[UserId]) {
        self.lock().blocked = users.iter().map(|u| u.get()).collect();
    }

    /// Parks the next `times` block list reads after the server took their
    /// snapshot, until [`FakeServer::release_block_reads`].
    pub fn hold_next_block_reads(&self, times: u32) {
        self.lock().block_hold = times;
        self.inner.block_gate.send_replace(true);
    }

    /// How many block list reads wait on the hold now.
    pub fn block_reads_waiting(&self) -> u32 {
        self.lock().block_parked
    }

    /// Lets the parked block list reads answer (with their old snapshots).
    pub fn release_block_reads(&self) {
        self.inner.block_gate.send_replace(false);
    }

    /// The blocked users, in list order.
    pub fn blocked(&self) -> Vec<UserId> {
        self.lock()
            .blocked
            .iter()
            .filter_map(|&u| UserId::new(u))
            .collect()
    }

    /// Every privacy call the store answered (not the refused ones), as
    /// `METHOD path`.
    pub fn privacy_calls(&self) -> Vec<String> {
        self.lock().privacy_calls.clone()
    }

    /// The body of every accepted profile save so far.
    pub fn profile_saves(&self) -> Vec<Value> {
        self.lock().profile_saves.clone()
    }

    /// The path of every search request so far.
    pub fn searches(&self) -> Vec<String> {
        self.lock().searches.clone()
    }

    // ----- client frames ----------------------------------------------------

    fn on_client(&self, conn: u64, text: &str) {
        let Ok(f) = serde_json::from_str::<Value>(text) else {
            return;
        };
        let mut st = self.lock();
        let token = st
            .conns
            .get(&conn)
            .and_then(|c| c.token.clone())
            .or_else(|| f["payload"]["token"].as_str().map(str::to_owned));
        st.log.push((token, f.clone()));
        st.handle(conn, &f);
        drop(st);
        self.touched();
    }

    fn remove(&self, conn: u64) {
        self.lock().conns.remove(&conn);
        self.touched();
    }
}

/// Panics on a frame in a shape the real server does not send.
fn check(kind: &str, payload: &Value) {
    let foreign = Shapes::foreign(kind, payload);
    assert!(
        foreign.is_empty(),
        "the real server does not send this {kind}: {foreign:?}"
    );
}

/// [`check`] for the text of a whole frame. Text that is no frame at all
/// is wrong on purpose.
fn check_text(text: &str) {
    if let Ok(f) = serde_json::from_str::<Value>(text)
        && let Some(kind) = f["type"].as_str()
    {
        check(kind, &f["payload"]);
    }
}

impl State {
    fn push(&mut self, conn: u64, text: String) {
        check_text(&text);
        self.send_text(conn, text);
    }

    fn push_patched(&mut self, conn: u64, text: String, wrong_on_purpose: bool) {
        if wrong_on_purpose {
            self.send_text(conn, text);
        } else {
            self.push(conn, text);
        }
    }

    fn send_text(&mut self, conn: u64, text: String) {
        let Some(c) = self.conns.get_mut(&conn) else {
            return;
        };
        if c.tx.try_send(Out::Text(text)).is_err() {
            let _ = c.tx.try_send(Out::Cut);
            return;
        }
        if let Some(n) = c.cut_after.as_mut() {
            *n = n.saturating_sub(1);
            if *n == 0 {
                let _ = c.tx.try_send(Out::Cut);
                c.cut_after = None;
                self.conns.remove(&conn);
            }
        }
    }

    fn push_seq(&mut self, conn: u64, seq: u64, kind: &str, payload: &Value) {
        let skip = std::mem::take(&mut self.script.skip_cseq);
        if skip {
            // A frame the server could not deliver: the next resume of this
            // connection takes the full `ready` (protocol.md "Delivery
            // guarantee").
            self.script.force_full = true;
        }
        let Some(c) = self.conns.get_mut(&conn) else {
            return;
        };
        c.cseq += if skip { 2 } else { 1 };
        let cseq = c.cseq;
        self.send_text(
            conn,
            frame(kind, payload.clone(), Some(seq), Some(cseq), None),
        );
    }

    /// Sequences, stores and sends a frame; `channel` limits live delivery
    /// to connections focused on it.
    fn broadcast(&mut self, kind: &str, payload: Value, channel: Option<i64>) {
        check(kind, &payload);
        self.store_and_send(kind, payload, channel);
    }

    fn store_and_send(&mut self, kind: &str, payload: Value, channel: Option<i64>) {
        self.seq += 1;
        let seq = self.seq;
        if self.ring.len() >= RING {
            self.ring.pop_front();
        }
        self.ring.push_back((seq, kind.to_owned(), payload.clone()));
        let targets: Vec<u64> = self
            .conns
            .iter()
            .filter(|(_, c)| c.account.is_some() && (channel.is_none() || c.focus == channel))
            .map(|(id, _)| *id)
            .collect();
        for id in targets {
            self.push_seq(id, seq, kind, &payload);
        }
    }

    fn ready(&self, viewer: Option<i64>) -> Value {
        let voice: Vec<Value> = self
            .conns
            .values()
            .filter_map(|c| {
                let a = c.account.as_ref()?;
                c.call
                    .map(|ch| rows::listed_voice_state(self.voice_row(ch, a.id, &a.name)))
            })
            .collect();
        let mut ready = rows::ready();
        ready["channels"] = json!(self.channels);
        ready["members"] = json!(self.population.members);
        ready["roles"] = json!(self.population.roles);
        ready["voice_states"] = json!(voice);
        ready["voice_channel_sessions"] = self
            .voice_sessions
            .iter()
            .filter(|(ch, _)| self.conns.values().any(|c| c.call == Some(**ch)))
            .map(|(_, s)| s.clone())
            .collect();
        // The one opened last is first, as in `GET /dms`.
        ready["dm_channels"] = self
            .dms
            .values()
            .rev()
            .cloned()
            .map(rows::listed_dm)
            .chain(viewer.into_iter().flat_map(|v| self.group_summaries(v)))
            .collect();
        ready["threads"] = viewer
            .map(|v| self.followed(v))
            .into_iter()
            .flatten()
            .collect();
        ready
    }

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

    /// As the server's limiter: one a user every 10 s, the rest refused
    /// with `RATE_LIMITED`. An accepted one is stored and answered with a
    /// `presence` broadcast, except an Idle hidden by another connection of
    /// the user that is active.
    fn presence_update(&mut self, conn: u64, p: &Value, id: Option<&str>) {
        let Some(user) = self
            .conns
            .get(&conn)
            .and_then(|c| c.account.as_ref())
            .map(|a| a.id)
        else {
            return;
        };
        let now = tokio::time::Instant::now();
        if self
            .presence_at
            .get(&user)
            .is_some_and(|t| now.saturating_duration_since(*t) < Duration::from_secs(10))
        {
            self.push(
                conn,
                frame(
                    "error",
                    json!({"code": "RATE_LIMITED", "message": "too many presence updates"}),
                    None,
                    None,
                    id,
                ),
            );
            return;
        }
        self.presence_at.insert(user, now);
        let sets_text = p["custom_status"].as_str().is_some_and(|t| !t.is_empty());
        if let Some(code) = self.script.refuse_status.filter(|_| sets_text) {
            let refusal = json!({"code": code, "message": "refused"});
            self.push(conn, frame("error", refusal, None, None, id));
            return;
        }
        let status = p["status"].as_str().unwrap_or("online");
        self.set_status(user, Some(conn), status, p.get("custom_status"));
    }

    /// Stores `status` for `user`, as chosen on `conn` (`None`: on a device
    /// that is not connected here). A chosen status counts for all of the
    /// user's connections, an Idle only for its own.
    fn set_status(&mut self, user: i64, conn: Option<u64>, status: &str, custom: Option<&Value>) {
        self.statuses.insert(user, status.to_owned());
        let mut hidden = false;
        for (id, c) in &mut self.conns {
            if c.account.as_ref().is_some_and(|a| a.id == user) {
                if status != "idle" || conn == Some(*id) {
                    status.clone_into(&mut c.status);
                } else {
                    hidden |= c.status != "idle";
                }
            }
        }
        if hidden {
            return;
        }
        let mut frame =
            json!({"user_id": user, "status": status, "activity": null, "listening": null});
        if let Some(text) = custom {
            frame["custom_status"] = text.clone();
        }
        // Sent to everyone as is; the real server tells others "offline"
        // for an invisible user.
        self.broadcast("presence", frame, None);
    }

    fn auth(&mut self, conn: u64, p: &Value) {
        self.auths += 1;
        let token = p["token"].as_str().unwrap_or_default().to_owned();
        let close = |st: &mut Self, code: u16| {
            if let Some(c) = st.conns.remove(&conn) {
                let _ = c.tx.try_send(Out::Close(code));
            }
        };
        let account = self.accounts.get(&token).cloned();
        let reject = std::mem::take(&mut self.script.reject_auth);
        let Some(account) = account.filter(|_| !reject) else {
            self.push(
                conn,
                frame(
                    "auth_error",
                    json!({"message": "invalid token"}),
                    None,
                    None,
                    None,
                ),
            );
            close(self, 1008);
            return;
        };
        let refuse_epoch = std::mem::take(&mut self.script.refuse_epoch);
        if refuse_epoch || p["epoch"].as_u64() != Some(u64::from(owncord_proto::PROTOCOL_EPOCH)) {
            self.push(
                conn,
                frame(
                    "auth_error",
                    json!({"message": "update the client", "code": "protocol_epoch_unsupported",
                           "client_epoch": p["epoch"], "server_epoch": 3, "min_epoch": 3}),
                    None,
                    None,
                    None,
                ),
            );
            close(self, 1008);
            return;
        }
        if self.script.busy > 0 {
            self.script.busy -= 1;
            let ms = self.script.busy_ms;
            self.push(
                conn,
                frame(
                    "error",
                    json!({"code": "SERVER_BUSY", "message": "server busy, retrying shortly", "retry_after_ms": ms}),
                    None,
                    None,
                    None,
                ),
            );
            close(self, 1013);
            return;
        }
        // The same device session reconnecting replaces its older socket.
        let replaced: Vec<u64> = self
            .conns
            .iter()
            .filter(|(id, c)| **id != conn && c.token.as_deref() == Some(token.as_str()))
            .map(|(id, _)| *id)
            .collect();
        for old in replaced {
            self.push(
                old,
                frame(
                    "error",
                    json!({"code": "SESSION_REPLACED", "message": "replaced"}),
                    None,
                    None,
                    None,
                ),
            );
            if let Some(c) = self.conns.remove(&old) {
                let _ = c.tx.try_send(Out::Close(4000));
            }
        }
        let cut_after = self.script.cut_after_frames.take();
        if let Some(c) = self.conns.get_mut(&conn) {
            c.account = Some(account.clone());
            c.token = Some(token);
            c.cut_after = cut_after;
            c.focus = p["active_channel_id"].as_i64();
        }
        let last_seq = p["last_seq"].as_u64().unwrap_or(0);
        let ignore_full = std::mem::take(&mut self.script.ignore_full_state);
        let full = (p["full_state"].as_bool().unwrap_or(false) && !ignore_full)
            || std::mem::take(&mut self.script.force_full);
        let oldest = self.ring.front().map_or(self.seq + 1, |(s, _, _)| *s);
        let replay = last_seq > 0 && !full && last_seq <= self.seq && last_seq + 1 >= oldest;
        let status = self
            .statuses
            .get(&account.id)
            .cloned()
            .unwrap_or_else(|| "online".to_owned());
        if let Some(c) = self.conns.get_mut(&conn) {
            c.status.clone_from(&status);
        }
        let mut user = rows::member(account.id, &account.name);
        user["status"] = json!(status);
        let source = if replay { "buffer" } else { "none" };
        let patch = self.script.auth_ok_patch.take();
        let wrong = patch.is_some() && self.script.patches_are_wrong;
        let ok = patched(rows::auth_ok(&user, source), patch);
        self.push_patched(conn, frame("auth_ok", ok, None, None, None), wrong);
        if replay {
            let mut missed: Vec<(u64, String, Value)> = self
                .ring
                .iter()
                .filter(|(s, _, _)| *s > last_seq)
                .cloned()
                .collect();
            if self.script.voice_replayed_last {
                missed.sort_by_key(|(_, kind, _)| kind.starts_with("voice_"));
            }
            for (s, k, v) in missed {
                self.push_seq(conn, s, &k, &v);
            }
            self.resumed_pins(conn);
        } else {
            self.send_ready(conn);
        }
    }

    fn send_ready(&mut self, conn: u64) {
        let patch = self.script.ready_patches.pop_front();
        let viewer = self.author(conn);
        let mut ready = self.ready(viewer);
        if let Some(user) = viewer {
            self.ready_pins(user, &mut ready);
        }
        let wrong = patch.is_some() && self.script.patches_are_wrong;
        let ready = frame("ready", patched(ready, patch), None, None, None);
        if self.script.hold_ready {
            self.held_ready.push((conn, ready, wrong));
        } else {
            self.push_patched(conn, ready, wrong);
        }
    }

    fn chat_send(&mut self, conn: u64, p: &Value, id: Option<&str>) {
        if self.script.swallow_sends {
            return;
        }
        if let Some(code) = self.script.refuse_sends {
            self.push(
                conn,
                frame(
                    "error",
                    json!({"code": code, "message": "refused"}),
                    None,
                    None,
                    id,
                ),
            );
            return;
        }
        let Some(account) = self.conns.get(&conn).and_then(|c| c.account.clone()) else {
            return;
        };
        let channel = p["channel_id"].as_i64().unwrap_or(0);
        let cmid = p["client_message_id"].as_str().map(str::to_owned);
        let refuse = |st: &mut Self, code: &str| {
            let e = json!({"code": code, "message": "not sent"});
            st.push(conn, frame("error", e, None, None, id));
        };
        // As the server's limiters: the rate counts retries too, slow mode
        // only a message that is new.
        let now = tokio::time::Instant::now();
        let recent = self.sends_at.entry(account.id).or_default();
        recent.retain(|t| now.saturating_duration_since(*t) < Duration::from_secs(1));
        if recent.len() >= 10 {
            return refuse(self, "RATE_LIMITED");
        }
        recent.push_back(now);
        if let Some(c) = &cmid
            && let Some((mid, ts)) = self.receipts.get(&(account.id, c.clone())).cloned()
        {
            let mut ok = json!({"message_id": mid, "timestamp": ts, "client_message_id": c, "deduplicated": true});
            // The answer to a retry names the files left out as well.
            let skipped = self.replay_skipped(mid, &p["attachments"]);
            if !skipped.is_empty() {
                ok["skipped_attachment_ids"] = json!(skipped);
            }
            self.push(conn, frame("chat_send_ok", ok, None, None, id));
            return;
        }
        let (files, skipped) = self.attach(&p["attachments"]);
        if files.is_empty() && !skipped.is_empty() && p["content"] == "" {
            self.push(
                conn,
                frame(
                    "error",
                    json!({"code": "ATTACHMENTS_UNAVAILABLE", "message": "no file is available"}),
                    None,
                    None,
                    id,
                ),
            );
            return;
        }
        let held = self
            .channels
            .iter()
            .find(|c| c["id"] == channel && c["can_bypass_slow_mode"] == false)
            .and_then(|c| c["slow_mode"].as_u64())
            .unwrap_or(0);
        let key = (account.id, channel);
        if self
            .slow_at
            .get(&key)
            .is_some_and(|t| now.saturating_duration_since(*t) < Duration::from_secs(held))
        {
            return refuse(self, "SLOW_MODE");
        }
        self.slow_at.insert(key, now);
        let mid = self.next_msg;
        self.next_msg += 1;
        let ts = rows::WRITTEN.to_owned();
        let text = p["content"].as_str().unwrap_or_default();
        let mut msg = rows::message(mid, channel, account.id, &account.name, text);
        msg["attachments"] = json!(files);
        if let Some(parent) = p["reply_to"].as_i64() {
            msg["reply_to"] = json!(parent);
            if let Some((_, m)) = self.find(parent) {
                let text: String = m["content"]
                    .as_str()
                    .unwrap_or_default()
                    .chars()
                    .take(100)
                    .collect();
                msg["referenced_message"] = json!({
                    "id": parent, "user": rows::author(&m["user"]), "content": text,
                    "deleted": false, "has_attachments": false
                });
            }
        }
        self.messages
            .entry(channel)
            .or_default()
            .insert(mid, msg.clone());
        // Only history says how large a picture and how long a voice message is.
        for file in msg["attachments"].as_array_mut().into_iter().flatten() {
            if let Some(file) = file.as_object_mut() {
                for key in ["width", "height", "duration_ms", "waveform"] {
                    file.remove(key);
                }
            }
        }
        if let Some(c) = &cmid {
            self.receipts
                .insert((account.id, c.clone()), (mid, ts.clone()));
            msg["client_message_id"] = json!(c);
        }
        if std::mem::take(&mut self.script.cut_before_ack)
            && let Some(c) = self.conns.remove(&conn)
        {
            let _ = c.tx.try_send(Out::Cut);
        }
        if !self.script.drop_send_ok {
            let mut ok = json!({"message_id": mid, "timestamp": ts});
            if let Some(c) = &cmid {
                ok["client_message_id"] = json!(c);
            }
            if !skipped.is_empty() {
                ok["skipped_attachment_ids"] = json!(skipped);
            }
            self.push(conn, frame("chat_send_ok", ok, None, None, id));
        }
        self.broadcast("chat_message", msg, Some(channel));
    }

    fn voice_join(&mut self, conn: u64, p: &Value, id: Option<&str>) {
        let Some(account) = self.conns.get(&conn).and_then(|c| c.account.clone()) else {
            return;
        };
        if self.script.swallow_joins {
            return;
        }
        let channel = p["channel_id"].as_i64().unwrap_or(0);
        let seat = self.conns.get(&conn).and_then(|c| c.call);
        if let Some(code) = self.join_refusal(channel, seat, p["password"].as_str()) {
            let refusal = json!({"code": code, "message": "refused"});
            self.push(conn, frame("error", refusal, None, None, id));
            return;
        }
        if let Some((_, room)) = self
            .script
            .join_to_create
            .iter()
            .find(|(hub, _)| *hub == channel)
            .copied()
        {
            // protocol.md "voice_moved": the hub's join opens the member's
            // room and touches no call.
            self.push(
                conn,
                frame(
                    "voice_moved",
                    json!({"to_channel_id": room, "reason": "temp_room"}),
                    None,
                    None,
                    None,
                ),
            );
            return;
        }
        // One call per account: move it from any other connection.
        let holders: Vec<(u64, i64)> = self
            .conns
            .iter()
            .filter(|(cid, c)| {
                **cid != conn && c.account.as_ref().is_some_and(|a| a.id == account.id)
            })
            .filter_map(|(cid, c)| c.call.map(|ch| (*cid, ch)))
            .collect();
        for (old, old_channel) in holders {
            self.push(
                old,
                frame(
                    "voice_disconnected",
                    json!({"channel_id": old_channel, "reason": MOVED}),
                    None,
                    None,
                    None,
                ),
            );
            if let Some(c) = self.conns.get_mut(&old) {
                c.call = None;
            }
            if old_channel != channel {
                self.broadcast(
                    "voice_leave",
                    json!({"channel_id": old_channel, "user_id": account.id}),
                    None,
                );
            }
        }
        if let Some(old) = seat {
            // A switch: the server leaves the old channel itself.
            self.broadcast(
                "voice_leave",
                json!({"channel_id": old, "user_id": account.id}),
                None,
            );
        }
        if let Some(c) = self.conns.get_mut(&conn) {
            c.call = Some(channel);
        }
        // Like the real one, it does not name the join it answers.
        let token = frame(
            "voice_token",
            json!({"channel_id": channel, "token": "lk-token", "url": "/livekit",
                "direct_url": "", "is_key_holder": true}),
            None,
            None,
            None,
        );
        if self.script.hold_voice_tokens {
            self.held_tokens.push((conn, token));
        } else {
            self.push(conn, token);
        }
        self.voice_sessions_left();
        let row = self.voice_row(channel, account.id, &account.name);
        self.broadcast("voice_state", row, None);
        self.voice_session_joined(channel);
        if let Some(bitrate) = self.script.voice_bitrate {
            let config = json!({"channel_id": channel, "quality": "high", "bitrate": bitrate,
                "max_users": 0});
            self.push(conn, frame("voice_config", config, None, None, None));
        }
    }

    /// Why a `voice_join` of `channel` is refused, before anything changes.
    fn join_refusal(
        &self,
        channel: i64,
        seat: Option<i64>,
        password: Option<&str>,
    ) -> Option<&'static str> {
        let listed = |list: &[(i64, &'static str)]| {
            list.iter()
                .find(|(c, _)| *c == channel)
                .map(|(_, value)| *value)
        };
        if let Some(code) = listed(&self.script.refuse_joins) {
            return Some(code);
        }
        match (listed(&self.script.voice_passwords), password) {
            (Some(_), None) => return Some("PASSWORD_REQUIRED"),
            (Some(wanted), Some(given)) if wanted != given => return Some("WRONG_PASSWORD"),
            _ => {}
        }
        (seat == Some(channel)).then_some("ALREADY_JOINED")
    }

    /// A fresh token for the call this connection holds.
    fn voice_token_refresh(&mut self, conn: u64) {
        let Some(channel) = self.conns.get(&conn).and_then(|c| c.call) else {
            return;
        };
        self.push(
            conn,
            frame(
                "voice_token",
                json!({"channel_id": channel, "token": "lk-token-2", "url": "/livekit",
                    "is_key_holder": false}),
                None,
                None,
                None,
            ),
        );
    }

    fn voice_leave(&mut self, conn: u64) {
        let Some(c) = self.conns.get_mut(&conn) else {
            return;
        };
        let (Some(ch), Some(a)) = (c.call.take(), c.account.clone()) else {
            return;
        };
        self.voice_sessions_left();
        if self.script.silent_leaves {
            return;
        }
        self.broadcast(
            "voice_leave",
            json!({"channel_id": ch, "user_id": a.id}),
            None,
        );
    }
}

async fn serve(server: FakeServer, id: u64, mut conn: ServerConn, mut rx: mpsc::Receiver<Out>) {
    let mut frozen = false;
    loop {
        if frozen {
            // Half-open: nothing is read or written until the test cuts it.
            match rx.recv().await {
                Some(Out::Cut) | None => break,
                Some(_) => continue,
            }
        }
        // Cancel safety: both receives are cancel-safe.
        let incoming = tokio::select! {
            out = rx.recv() => {
                match out {
                    Some(Out::Text(t)) => {
                        if send(&mut conn, t).await.is_err() {
                            break;
                        }
                        continue;
                    }
                    Some(Out::Close(code)) => {
                        if let ServerConn::Tls(ws) = conn {
                            (*ws).close(code).await;
                        }
                        server.remove(id);
                        return;
                    }
                    Some(Out::Freeze) => {
                        frozen = true;
                        continue;
                    }
                    Some(Out::Cut) | None => break,
                }
            }
            text = recv(&mut conn) => text,
        };
        match incoming {
            Some(Incoming::Text(t)) => server.on_client(id, &t),
            Some(Incoming::Ping) => {
                if let ServerConn::Mem(m) = &conn {
                    let _ = m.tx.try_send(MemFrame::Ping);
                }
            }
            None => break,
        }
    }
    server.remove(id);
}

enum Incoming {
    Text(String),
    Ping,
}

async fn recv(conn: &mut ServerConn) -> Option<Incoming> {
    match conn {
        ServerConn::Mem(m) => match m.rx.recv().await? {
            MemFrame::Text(t) => Some(Incoming::Text(t)),
            MemFrame::Ping => Some(Incoming::Ping),
        },
        ServerConn::Tls(ws) => ws.recv().await.map(Incoming::Text),
    }
}

async fn send(conn: &mut ServerConn, text: String) -> Result<(), ()> {
    match conn {
        ServerConn::Mem(m) => m.tx.send(MemFrame::Text(text)).await.map_err(|_| ()),
        ServerConn::Tls(ws) => ws.send(text).await.map_err(|_| ()),
    }
}

/// A device the test drives directly.
#[derive(Debug)]
pub struct VirtualDevice {
    server: FakeServer,
    id: u64,
    rx: mpsc::Receiver<Out>,
}

impl VirtualDevice {
    /// Sends a client frame as this device.
    pub fn send(&self, kind: &str, payload: Value) {
        let f =
            json!({"type": kind, "payload": payload, "id": "00000000-0000-4000-8000-000000000001"});
        self.server.on_client(self.id, &f.to_string());
    }

    /// Frames received so far (non-blocking), parsed.
    pub fn received(&mut self) -> Vec<Value> {
        let mut out = Vec::new();
        while let Ok(o) = self.rx.try_recv() {
            if let Out::Text(t) = o
                && let Ok(v) = serde_json::from_str(&t)
            {
                out.push(v);
            }
        }
        out
    }

    /// The call this device holds, per the server.
    pub fn call(&self) -> Option<i64> {
        self.server.call_of(self.id)
    }
}

pub(super) fn dm_summary(channel: i64, user: i64, unread: u32) -> Value {
    let peer = rows::dm_user(user);
    json!({
        "channel_id": channel, "name": "", "is_group": false, "icon": "",
        "recipient": peer.clone(), "recipients": [peer],
        "last_message_id": null, "last_message": "", "last_message_at": "",
        "unread_count": unread, "mention_count": 0
    })
}

struct FakeAssets {
    server: FakeServer,
}

impl AssetSource for FakeAssets {
    fn emoji(&self) -> BoxFuture<'static, Result<Vec<WireEmoji>, ApiError>> {
        let server = self.server.clone();
        Box::pin(async move {
            let list = {
                let mut st = server.lock();
                st.emoji_reads += 1;
                st.emoji.clone()
            };
            serde_json::from_value(Value::Array(list)).map_err(|_| ApiError::BadReply)
        })
    }

    fn stickers(&self) -> BoxFuture<'static, Result<Vec<WireSticker>, ApiError>> {
        let server = self.server.clone();
        Box::pin(async move {
            let list = server.lock().stickers.clone();
            serde_json::from_value(Value::Array(list)).map_err(|_| ApiError::BadReply)
        })
    }
}

/// The DM routes; `viewer` is the user who calls them (`None`: the shared
/// one-viewer seat of [`FakeServer::dms`], with no group routes).
#[derive(Clone)]
struct FakeDms {
    server: FakeServer,
    viewer: Option<i64>,
}

struct FakeProfile {
    server: FakeServer,
}

/// The server's rules for the profile text (api.md `PATCH /users/me`).
fn profile_text_ok(body: &Value) -> bool {
    let collapsed = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let name_ok = match body.get("display_name") {
        None => true,
        Some(v) => v
            .as_str()
            .is_some_and(|s| collapsed(s).chars().count() <= 32),
    };
    let about_ok = match body.get("about") {
        None => true,
        Some(v) => v.as_str().is_some_and(|s| s.chars().count() <= 300),
    };
    let color_ok = match body.get("banner_color") {
        None => true,
        Some(v) => v.as_str().is_some_and(|s| {
            s.is_empty()
                || s.strip_prefix('#').is_some_and(|d| {
                    matches!(d.len(), 3 | 6) && d.bytes().all(|b| b.is_ascii_hexdigit())
                })
        }),
    };
    name_ok && about_ok && color_ok
}

impl ProfileSource for FakeProfile {
    fn update_profile(&self, edit: ProfileEdit) -> BoxFuture<'static, Result<(), ApiError>> {
        let server = self.server.clone();
        Box::pin(async move {
            let http = |status, api_code| {
                ApiError::Transport(owncord_transport::TransportError::Http { status, api_code })
            };
            let mut body = serde_json::Map::new();
            body.insert("username".into(), json!(edit.username));
            for (key, v) in [
                ("display_name", &edit.changes.display_name),
                ("about", &edit.changes.about),
                ("banner_color", &edit.changes.banner_color),
            ] {
                if let Some(v) = v {
                    body.insert(key.into(), json!(v));
                }
            }
            let body = Value::Object(body);
            let mut st = server.lock();
            if let Some((status, code)) = st.profile_failures.pop_front() {
                return Err(http(status, code));
            }
            let Some(user) = st
                .accounts
                .values()
                .find(|a| a.name == edit.username)
                .map(|a| a.id)
            else {
                // Another username is a rename, which needs a login session.
                return Err(http(400, None));
            };
            if !profile_text_ok(&body) {
                return Err(http(400, None));
            }
            let held = st.profiles.entry(user).or_insert_with(|| json!({}));
            for key in ["display_name", "about", "banner_color"] {
                if let Some(v) = body.get(key) {
                    held[key] = if v == "" {
                        Value::Null
                    } else if key == "banner_color" {
                        json!(v.as_str().unwrap_or_default().to_ascii_lowercase())
                    } else {
                        v.clone()
                    };
                }
            }
            let held = held.clone();
            st.profile_saves.push(body);
            st.broadcast(
                "user_update",
                json!({
                    "user_id": user, "username": edit.username, "avatar": null,
                    "display_name": held.get("display_name").cloned().unwrap_or(Value::Null),
                    "about": held.get("about").cloned().unwrap_or(Value::Null),
                    "banner": null,
                    "banner_color": held.get("banner_color").cloned().unwrap_or(Value::Null),
                }),
                None,
            );
            drop(st);
            server.touched();
            Ok(())
        })
    }

    fn note(&self, user: UserId) -> BoxFuture<'static, Result<String, ApiError>> {
        let server = self.server.clone();
        Box::pin(async move {
            let mut st = server.lock();
            refuse_note(&mut st)?;
            Ok(st.notes.get(&user.get()).cloned().unwrap_or_default())
        })
    }

    fn set_note(&self, user: UserId, text: String) -> BoxFuture<'static, Result<String, ApiError>> {
        let server = self.server.clone();
        Box::pin(async move {
            let mut st = server.lock();
            refuse_note(&mut st)?;
            let text = text.trim().to_owned();
            if text.chars().count() > 256 {
                return Err(ApiError::Transport(
                    owncord_transport::TransportError::Http {
                        status: 400,
                        api_code: None,
                    },
                ));
            }
            if text.is_empty() {
                st.notes.remove(&user.get());
            } else {
                st.notes.insert(user.get(), text.clone());
            }
            Ok(text)
        })
    }
}

/// The refusal queued with `fail_next_note`, if any.
fn refuse_note(st: &mut State) -> Result<(), ApiError> {
    match st.note_failures.pop_front() {
        Some(status) => Err(ApiError::Transport(
            owncord_transport::TransportError::Http {
                status,
                api_code: None,
            },
        )),
        None => Ok(()),
    }
}

struct FakePrivacy {
    server: FakeServer,
}

impl FakePrivacy {
    /// Runs `f` on the state unless a refusal is queued.
    fn call<T: Send + 'static>(
        &self,
        what: String,
        f: impl FnOnce(&mut State) -> T + Send + 'static,
    ) -> BoxFuture<'static, Result<T, ApiError>> {
        let server = self.server.clone();
        Box::pin(async move {
            let mut st = server.lock();
            if let Some((status, api_code)) = st.privacy_failures.pop_front() {
                return Err(ApiError::Transport(
                    owncord_transport::TransportError::Http { status, api_code },
                ));
            }
            st.privacy_calls.push(what);
            Ok(f(&mut st))
        })
    }
}

impl PrivacySource for FakePrivacy {
    fn get_dm_privacy(&self) -> BoxFuture<'static, Result<DmPrivacy, ApiError>> {
        self.call("GET /api/v1/users/me/privacy".into(), |st| st.dm_privacy)
    }

    fn set_dm_privacy(&self, value: DmPrivacy) -> BoxFuture<'static, Result<DmPrivacy, ApiError>> {
        self.call("PUT /api/v1/users/me/privacy".into(), move |st| {
            st.dm_privacy = value;
            st.dm_privacy
        })
    }

    fn list_blocks(&self) -> BoxFuture<'static, Result<Vec<UserId>, ApiError>> {
        let server = self.server.clone();
        let read = self.call("GET /api/v1/blocks".into(), |st| {
            let parked = st.block_hold > 0;
            if parked {
                st.block_hold -= 1;
                st.block_parked += 1;
            }
            let list = st.blocked.iter().filter_map(|&u| UserId::new(u)).collect();
            (list, parked)
        });
        Box::pin(async move {
            let (list, parked) = read.await?;
            if parked {
                let mut gate = server.inner.block_gate.subscribe();
                let _ = gate.wait_for(|held| !*held).await;
                server.lock().block_parked -= 1;
            }
            Ok(list)
        })
    }

    fn block(&self, user: UserId) -> BoxFuture<'static, Result<(), ApiError>> {
        self.call(format!("PUT /api/v1/blocks/{user}"), move |st| {
            if !st.blocked.contains(&user.get()) {
                st.blocked.push(user.get());
            }
        })
    }

    fn unblock(&self, user: UserId) -> BoxFuture<'static, Result<(), ApiError>> {
        self.call(format!("DELETE /api/v1/blocks/{user}"), move |st| {
            st.blocked.retain(|&u| u != user.get());
        })
    }
}

struct FakeHistory {
    server: FakeServer,
    viewer: Option<i64>,
}

impl HistorySource for FakeHistory {
    /// Pages of at most [`HISTORY_PAGE`] messages, newest first for
    /// `Latest` and `Before`, oldest first for `After`; `has_more` says whether more lie
    /// beyond the page in that direction.
    fn fetch(
        &self,
        channel: ChannelId,
        query: HistoryQuery,
    ) -> BoxFuture<'static, Result<MessagePage, ApiError>> {
        let server = self.server.clone();
        let viewer = self.viewer;
        Box::pin(async move {
            let (msgs, has_more): (Vec<Value>, bool) = {
                let mut st = server.lock();
                st.check_consent(channel.get())?;
                let all = st.messages.get(&channel.get());
                match (all, query) {
                    (None, _) => (Vec::new(), false),
                    (Some(m), HistoryQuery::Latest) => (
                        m.values().rev().take(HISTORY_PAGE).cloned().collect(),
                        m.len() > HISTORY_PAGE,
                    ),
                    (Some(m), HistoryQuery::After(after)) => {
                        let rest = m.range(after.get() + 1..);
                        let count = rest.clone().count();
                        (
                            rest.take(HISTORY_PAGE).map(|(_, v)| v.clone()).collect(),
                            count > HISTORY_PAGE,
                        )
                    }
                    (Some(m), HistoryQuery::Message(id)) => (
                        m.range(..=id.get())
                            .next_back()
                            .map(|(_, v)| v.clone())
                            .into_iter()
                            .collect(),
                        false,
                    ),
                    (Some(m), HistoryQuery::Before(before)) => {
                        let rest = m.range(..before.get());
                        let count = rest.clone().count();
                        (
                            rest.rev()
                                .take(HISTORY_PAGE)
                                .map(|(_, v)| v.clone())
                                .collect(),
                            count > HISTORY_PAGE,
                        )
                    }
                }
            };
            let msgs = server.with_reactions(msgs, viewer);
            let page = json!({"messages": msgs, "has_more": has_more});
            server.reply("GET messages", page)
        })
    }

    fn set_pinned(
        &self,
        channel: ChannelId,
        message: MessageId,
        pinned: bool,
    ) -> BoxFuture<'static, Result<(), ApiError>> {
        let server = self.server.clone();
        Box::pin(async move { server.set_pinned(channel.get(), message.get(), pinned) })
    }

    fn pins(&self, channel: ChannelId) -> BoxFuture<'static, Result<MessagePage, ApiError>> {
        let server = self.server.clone();
        let viewer = self.viewer;
        Box::pin(async move {
            server.lock().check_consent(channel.get())?;
            let msgs = server.pinned(channel.get());
            let msgs = server.with_reactions(msgs, viewer);
            let page = json!({"messages": msgs, "has_more": false});
            server.reply("GET pins", page)
        })
    }

    /// Half of [`AROUND_PAGE`] before the message, the message, the rest
    /// after it, oldest first; a message the store does not hold in
    /// `channel` is a 404.
    fn around(
        &self,
        channel: ChannelId,
        message: MessageId,
    ) -> BoxFuture<'static, Result<AroundPage, ApiError>> {
        let server = self.server.clone();
        let viewer = self.viewer;
        Box::pin(async move {
            let (msgs, has_before, has_after) = {
                let mut st = server.lock();
                st.check_consent(channel.get())?;
                st.arounds.push((channel.get(), message.get()));
                let Some(m) = st
                    .messages
                    .get(&channel.get())
                    .filter(|m| m.contains_key(&message.get()))
                else {
                    return Err(ApiError::Transport(
                        owncord_transport::TransportError::Http {
                            status: 404,
                            api_code: None,
                        },
                    ));
                };
                let half = AROUND_PAGE / 2;
                let before: Vec<Value> = m
                    .range(..message.get())
                    .rev()
                    .take(half)
                    .map(|(_, v)| v.clone())
                    .collect();
                let after: Vec<Value> = m
                    .range(message.get()..)
                    .take(AROUND_PAGE - half)
                    .map(|(_, v)| v.clone())
                    .collect();
                let has_before = m.range(..message.get()).count() > half;
                let has_after = m.range(message.get()..).count() > AROUND_PAGE - half;
                let mut msgs: Vec<Value> = before.into_iter().rev().collect();
                msgs.extend(after);
                (msgs, has_before, has_after)
            };
            let msgs = server.with_reactions(msgs, viewer);
            let reply = json!({"messages": msgs, "has_more_before": has_before, "has_more_after": has_after});
            server.reply("GET messages around", reply)
        })
    }

    fn reaction_users(
        &self,
        _channel: ChannelId,
        message: MessageId,
        emoji: &str,
    ) -> BoxFuture<'static, Result<owncord_proto::payloads::ReactionUsers, ApiError>> {
        let users = self.server.reaction_users(message.get(), emoji);
        let reply = self
            .server
            .reply("GET reaction users", json!({"users": users}));
        Box::pin(async move { reply })
    }

    fn threads(
        &self,
        channel: ChannelId,
        query: owncord_core::ThreadQuery,
    ) -> BoxFuture<'static, Result<owncord_proto::payloads::ThreadPage, ApiError>> {
        let server = self.server.clone();
        Box::pin(async move {
            let query = forums::ListQuery {
                archived: query.archived,
                created: query.sort == owncord_core::ForumSort::Created,
                tags: query.tags.iter().map(|t| t.get()).collect(),
                limit: query.limit.and_then(|n| n.try_into().ok()),
                before: query.before,
            };
            server.reply("GET threads", server.thread_page(channel.get(), &query))
        })
    }

    fn thread(
        &self,
        id: ChannelId,
    ) -> BoxFuture<'static, Result<owncord_proto::payloads::ThreadInfo, ApiError>> {
        let server = self.server.clone();
        Box::pin(async move {
            let info = server.thread_by_id(id.get()).ok_or(ApiError::Transport(
                owncord_transport::TransportError::Http {
                    status: 404,
                    api_code: None,
                },
            ))?;
            server.reply("GET thread", info)
        })
    }
}

/// Search over the fake's store, simpler than the server's: every word (any
/// case) must be in the text, `from:` names the author's username and
/// `in:` the channel's name; other filters are ignored. Hits are newest
/// first in either order; `next_before` follows the server (none for
/// relevance with words).
#[derive(Debug)]
pub struct FakeSearch {
    server: FakeServer,
}

impl SearchSource for FakeSearch {
    fn search(&self, request: SearchRequest) -> BoxFuture<'static, Result<SearchPage, ApiError>> {
        let server = self.server.clone();
        Box::pin(async move {
            let reply = {
                let mut st = server.lock();
                st.searches.push(request.path());
                if let Some(status) = st.script.search_status.take() {
                    return Err(ApiError::Transport(
                        owncord_transport::TransportError::Http {
                            status,
                            api_code: None,
                        },
                    ));
                }
                st.search(&request)
            };
            server.reply("GET search", reply)
        })
    }
}

impl State {
    fn search(&self, request: &SearchRequest) -> Value {
        let (mut words, mut from, mut inside) = (Vec::new(), Vec::new(), Vec::new());
        let mut rest = request.query.as_str();
        loop {
            rest = rest.trim_start();
            if rest.is_empty() {
                break;
            }
            let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
            let (mut token, mut after) = rest.split_at(end);
            // A quoted filter value runs to its closing quote or the end.
            if let Some((k, v)) = token.split_once(':')
                && v.starts_with('"')
            {
                let open = k.len() + 2;
                let close = rest[open..].find('"').map_or(rest.len(), |c| open + c + 1);
                (token, after) = rest.split_at(close);
            }
            rest = after;
            let filter = token
                .split_once(':')
                .map(|(k, v)| (k, v.trim_matches('"').to_lowercase()));
            match filter {
                Some((_, v)) if v.is_empty() => {}
                Some((k, v)) if k.eq_ignore_ascii_case("from") => {
                    from.push(v.trim_start_matches('@').to_owned());
                }
                Some((k, v)) if k.eq_ignore_ascii_case("in") => {
                    inside.push(v.trim_start_matches('#').to_owned());
                }
                Some((k, _)) if ignored_filter(k) => {}
                _ => words.push(token.to_lowercase()),
            }
        }
        let name_of = |channel: i64| {
            self.channels
                .iter()
                .find(|c| c["id"] == channel)
                .and_then(|c| c["name"].as_str())
                .unwrap_or("")
                .to_owned()
        };
        let mut hits: Vec<(i64, &Value)> = self
            .messages
            .iter()
            .filter(|(ch, _)| request.channel.is_none_or(|c| c.get() == **ch))
            .filter(|(ch, _)| inside.is_empty() || inside.contains(&name_of(**ch).to_lowercase()))
            .flat_map(|(_, m)| m.iter().map(|(id, v)| (*id, v)))
            .filter(|(id, _)| request.before.is_none_or(|b| *id < b.get()))
            .filter(|(_, v)| {
                let text = v["content"].as_str().unwrap_or("").to_lowercase();
                let user = v["user"]["username"].as_str().unwrap_or("").to_lowercase();
                words.iter().all(|w| text.contains(w.as_str()))
                    && (from.is_empty() || from.contains(&user))
            })
            .collect();
        hits.sort_by_key(|(id, _)| std::cmp::Reverse(*id));
        let limit = usize::try_from(request.limit.clamp(1, 100)).unwrap_or(100);
        let more = hits.len() > limit;
        hits.truncate(limit);
        let paged = request.sort == SearchSort::Recent || words.is_empty();
        let next_before = (paged && more)
            .then(|| hits.last().map(|(id, _)| *id))
            .flatten();
        let results: Vec<Value> = hits
            .iter()
            .map(|(id, v)| {
                let channel = v["channel_id"].as_i64().unwrap_or(0);
                json!({
                    "message_id": id, "channel_id": channel, "channel_name": name_of(channel),
                    "user": rows::author(&v["user"]), "content": v["content"], "timestamp": v["timestamp"],
                    "mentions": [], "mentions_everyone": false,
                })
            })
            .collect();
        json!({"results": results, "next_before": next_before})
    }
}

/// Filter keys the fake ignores (everything the server knows but `from:`
/// and `in:`).
fn ignored_filter(key: &str) -> bool {
    ["before", "after", "during", "has", "mentions", "pinned"]
        .iter()
        .any(|k| k.eq_ignore_ascii_case(key))
}
