//! A real session on the modelled server, under paused time, and the two
//! views of what it reports: one applies every group as it comes, the other
//! takes them merged, whenever the test lets it.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};

use owncord_core::connection::BoxFuture;
use owncord_core::{
    ApiError, Connector, DeltaGroup, DeltaSink, DeltaView, DmSource, FrameReader, FrameWriter,
    HistoryEdge, HistoryQuery, HistorySource, MessageKey, NoAssets, NoChannels, NoDms, NoPrivacy,
    NoProfile, PushOutcome, RequestDecision, RowState, ServerSession, SessionCommand,
    SessionConfig, SessionHandle, SessionParams, SharedAccumulator, Socket, VisiblePanes,
    VoiceSignal, WallClock, WindowKey,
};
use owncord_proto::payloads::{
    AroundPage, DmList, DmRequestList, DmSummary, MessagePage, OpenDmReply, ThreadInfo,
};
use owncord_proto::{ChannelId, ClientMessageId, DmRequestId, MessageId, SessionId, UserId};
use owncord_transport::{TransportError, WsEvent};
use secrecy::SecretString;
use serde_json::{Value, from_value};
use tokio::sync::{mpsc, watch};
use tokio::time::{Duration, Instant, sleep};
use tokio_util::sync::CancellationToken;

use crate::server::{Ask, Call, Server};
use crate::world::{ME, PAGE, TEXT};

#[derive(Debug, Clone, Default)]
pub struct Shared(Arc<Mutex<Server>>);

impl Shared {
    pub fn lock(&self) -> MutexGuard<'_, Server> {
        self.0.lock().unwrap()
    }

    fn ask<T: Send + 'static>(
        &self,
        ask: Ask,
        read: fn(Value) -> serde_json::Result<T>,
    ) -> BoxFuture<'static, Result<T, ApiError>> {
        let rx = self.lock().call(ask);
        Box::pin(async move {
            let status = match rx.await {
                Ok(Ok(v)) => return Ok(read(v).unwrap()),
                Ok(Err(status)) => status,
                Err(_) => 503,
            };
            Err(ApiError::Transport(TransportError::Http {
                status,
                api_code: None,
            }))
        })
    }
}

struct Reader(mpsc::Receiver<String>);

impl FrameReader for Reader {
    fn next(&mut self) -> BoxFuture<'_, Result<WsEvent, TransportError>> {
        Box::pin(async {
            let closed = WsEvent::Closed { code: None };
            let got = self.0.recv().await;
            Ok(got.map_or(closed, WsEvent::Text))
        })
    }
}

struct Writer(Shared, u64);

impl FrameWriter for Writer {
    fn send_text(&mut self, text: String) -> BoxFuture<'_, Result<(), TransportError>> {
        let mut s = self.0.lock();
        let conn = s.conn.as_mut().filter(|c| c.id == self.1);
        let sent = conn.map(|c| c.uplink.push_back(text));
        Box::pin(async move { sent.ok_or(TransportError::Closed) })
    }

    fn ping(&mut self) -> BoxFuture<'_, Result<(), TransportError>> {
        Box::pin(async { Ok(()) })
    }

    fn close(self: Box<Self>) -> BoxFuture<'static, Result<(), TransportError>> {
        Box::pin(async { Ok(()) })
    }
}

impl Connector for Shared {
    fn connect(&self) -> BoxFuture<'static, Result<Socket, TransportError>> {
        let this = self.clone();
        Box::pin(async move {
            let (id, rx) = this.lock().accept();
            let reader: Box<dyn FrameReader> = Box::new(Reader(rx));
            let writer: Box<dyn FrameWriter> = Box::new(Writer(this, id));
            Ok((reader, writer))
        })
    }
}

impl HistorySource for Shared {
    fn fetch(
        &self,
        channel: ChannelId,
        query: HistoryQuery,
    ) -> BoxFuture<'static, Result<MessagePage, ApiError>> {
        let ch = channel.get();
        let ask = match query {
            HistoryQuery::Latest => Ask::Latest(ch),
            HistoryQuery::After(id) => Ask::After(ch, id.get()),
            HistoryQuery::Before(id) => Ask::Before(ch, id.get()),
            HistoryQuery::Message(id) => Ask::One(ch, id.get()),
        };
        self.ask(ask, from_value)
    }

    fn around(
        &self,
        channel: ChannelId,
        message: MessageId,
    ) -> BoxFuture<'static, Result<AroundPage, ApiError>> {
        self.ask(Ask::Around(channel.get(), message.get()), from_value)
    }

    fn set_pinned(
        &self,
        _channel: ChannelId,
        message: MessageId,
        pinned: bool,
    ) -> BoxFuture<'static, Result<(), ApiError>> {
        self.ask(Ask::Pin(message.get(), pinned), from_value)
    }

    fn thread(&self, id: ChannelId) -> BoxFuture<'static, Result<ThreadInfo, ApiError>> {
        self.ask(Ask::Thread(id.get()), from_value)
    }
}

/// The DM routes: only the list answers.
struct Dms(Shared);

type Reply<T> = BoxFuture<'static, Result<T, ApiError>>;

impl DmSource for Dms {
    fn list(&self) -> Reply<DmList> {
        self.0.ask(Ask::Dms, from_value)
    }
    fn open(&self, user: UserId) -> Reply<OpenDmReply> {
        NoDms.open(user)
    }
    fn close(&self, channel: ChannelId) -> Reply<()> {
        NoDms.close(channel)
    }
    fn create_group(&self, recipients: Vec<UserId>, name: String) -> Reply<DmSummary> {
        NoDms.create_group(recipients, name)
    }
    fn rename_group(&self, channel: ChannelId, name: String) -> Reply<Option<DmSummary>> {
        NoDms.rename_group(channel, name)
    }
    fn add_members(&self, channel: ChannelId, users: Vec<UserId>) -> Reply<Option<DmSummary>> {
        NoDms.add_members(channel, users)
    }
    fn remove_member(&self, channel: ChannelId, user: UserId) -> Reply<()> {
        NoDms.remove_member(channel, user)
    }
    fn transfer_owner(&self, channel: ChannelId, user: UserId) -> Reply<Option<DmSummary>> {
        NoDms.transfer_owner(channel, user)
    }
    fn remove_icon(&self, channel: ChannelId) -> Reply<Option<DmSummary>> {
        NoDms.remove_icon(channel)
    }
    fn list_requests(&self) -> Reply<DmRequestList> {
        NoDms.list_requests()
    }
    fn decide_request(&self, id: DmRequestId, decision: RequestDecision) -> Reply<()> {
        NoDms.decide_request(id, decision)
    }
}

/// Wall time that follows tokio's.
struct Clock(Instant);

impl WallClock for Clock {
    fn now_ms(&self) -> u64 {
        1_800_000_000_000 + u64::try_from(self.0.elapsed().as_millis()).unwrap()
    }
}

/// Keeps the groups as they come and merges them as the app does.
struct Tee {
    plain: Mutex<Vec<DeltaGroup>>,
    merged: SharedAccumulator,
}

impl DeltaSink for Tee {
    fn push(&self, group: DeltaGroup) -> PushOutcome {
        self.plain.lock().unwrap().push(group.clone());
        self.merged.push(group)
    }
}

pub struct Client {
    pub server: Shared,
    session: ServerSession,
    pub handle: SessionHandle,
    pub panes: watch::Sender<VisiblePanes>,
    sink: Arc<Tee>,
    /// Every group applied by itself.
    pub view: DeltaView,
    /// The groups as the accumulator merged them.
    pub merged: DeltaView,
    /// The messages sent here and not discarded.
    pub sent: Vec<ClientMessageId>,
    /// How many of the newest messages of each open window the next read
    /// must reach.
    fresh: BTreeMap<i64, usize>,
    /// The conversations that show something: main pane, DM and thread.
    opened: [Option<ChannelId>; 3],
    _voice: mpsc::Receiver<VoiceSignal>,
}

pub fn chan(id: i64) -> ChannelId {
    ChannelId::new(id).unwrap()
}

pub fn msg(id: i64) -> MessageId {
    MessageId::new(id).unwrap()
}

impl Client {
    pub fn start(server: Shared) -> Self {
        let id = SessionId::new(1).unwrap();
        let sink = Arc::new(Tee {
            plain: Mutex::default(),
            merged: SharedAccumulator::new(|| {}),
        });
        let (panes, panes_rx) = watch::channel(VisiblePanes {
            session_id: Some(id),
            main_channel: Some(chan(TEXT[0])),
            window_focused: true,
            ..VisiblePanes::default()
        });
        let (voice, _voice) = mpsc::channel(256);
        let session = ServerSession::spawn(SessionParams {
            session_id: id,
            token: SecretString::from("token"),
            identity_public_key: None,
            config: SessionConfig::default(),
            connector: Arc::new(server.clone()),
            history: Arc::new(server.clone()),
            dms: Arc::new(Dms(server.clone())),
            assets: Arc::new(NoAssets),
            profile_source: Arc::new(NoProfile),
            privacy_source: Arc::new(NoPrivacy),
            channels_source: Arc::new(NoChannels),
            warm: None,
            unsent: None,
            clock: Arc::new(Clock(Instant::now())),
            sink: sink.clone(),
            alerts: None,
            voice,
            panes: panes_rx,
            first_sign_in: false,
            leave_owed: false,
            rng_seed: Some(42),
            parent: CancellationToken::new(),
        });
        Self {
            server,
            handle: session.handle(),
            session,
            panes,
            sink,
            view: DeltaView::default(),
            merged: DeltaView::default(),
            sent: Vec::new(),
            fresh: BTreeMap::new(),
            opened: [None; 3],
            _voice,
        }
    }

    /// Lets the session do what it can do now.
    pub async fn settle(&mut self) {
        sleep(Duration::from_millis(1)).await;
        let groups = std::mem::take(&mut *self.sink.plain.lock().unwrap());
        self.view.apply_all(&groups);
        self.place();
    }

    /// The app draws: it takes what was merged so far.
    pub fn draw(&mut self) {
        let groups = self.sink.merged.take_all();
        self.merged.apply_all(groups.iter());
    }

    pub fn command(&self, cmd: SessionCommand) {
        self.handle.command(cmd).unwrap();
    }

    pub fn ids(&self, ch: i64) -> Vec<i64> {
        self.view.server_ids(WindowKey(chan(ch)))
    }

    /// Failed messages of the viewer in the open windows.
    pub fn failed(&self) -> Vec<ClientMessageId> {
        let rows = self
            .open()
            .into_iter()
            .filter_map(|ch| self.view.windows.get(&WindowKey(chan(ch))));
        rows.flatten()
            .filter(|r| matches!(r.state, RowState::Failed(_)))
            .filter_map(|r| match r.key {
                MessageKey::Local(id) => Some(id),
                MessageKey::Server(_) => None,
            })
            .collect()
    }

    /// Whether the viewer wrote row `id` of the window `ch`.
    pub fn is_mine(&self, ch: i64, id: i64) -> bool {
        let rows = self.view.windows.get(&WindowKey(chan(ch)));
        rows.into_iter()
            .flatten()
            .any(|r| r.key == MessageKey::Server(msg(id)) && r.author.get() == ME)
    }

    /// A conversation opens at its end, as soon as it shows anything.
    fn place(&mut self) {
        let p = *self.panes.borrow();
        let shows = |c: Option<ChannelId>| {
            c.is_some_and(|c| {
                let w = WindowKey(c);
                let rows = self.view.windows.get(&w).is_some_and(|r| !r.is_empty());
                let end = |h: &(HistoryEdge, HistoryEdge)| h.0 == HistoryEdge::End;
                rows || self.view.history.get(&w).is_some_and(end)
            })
        };
        let panes = [p.main_channel, p.open_dm, p.thread];
        for (i, pane) in panes.into_iter().enumerate() {
            if self.opened[i] != pane && shows(pane) {
                self.opened[i] = pane;
                self.panes.send_modify(|p| match i {
                    0 => p.main_at_bottom = true,
                    1 => p.dm_at_bottom = true,
                    _ => p.thread_at_bottom = true,
                });
            } else if pane.is_none() {
                self.opened[i] = None;
            }
        }
    }

    /// The open windows.
    pub fn open(&self) -> Vec<i64> {
        let p = *self.panes.borrow();
        let all = [p.main_channel, p.thread, p.open_dm];
        all.into_iter().flatten().map(ChannelId::get).collect()
    }

    /// Whatever is on its way arrives, in both directions.
    pub async fn catch_up(&mut self) {
        for _ in 0..2 {
            self.server.lock().flow();
            self.settle().await;
        }
    }

    /// Makes room for `n` new messages in `ch` and returns how many fit. A
    /// page here is a few messages and really a hundred: a channel on screen
    /// does not get more than one while the client still reads.
    pub async fn room(&mut self, ch: i64, n: usize) -> usize {
        if !self.open().contains(&ch) || !self.server.lock().connected() {
            return n;
        }
        let n = n.min(PAGE - 1);
        if self.fresh.get(&ch).is_some_and(|had| had + n >= PAGE) {
            self.quiet().await;
        }
        *self.fresh.entry(ch).or_default() += n;
        n
    }

    /// Message `id` of `ch` is about to change. Until the server knows that
    /// the client looks there, the client learns of it from the newest page:
    /// the message must be on it, and the window at the present.
    pub async fn touch(&mut self, ch: i64, id: i64) {
        let (depth, far) = {
            let s = self.server.lock();
            if !self.open().contains(&ch) || !s.connected() || s.hears(ch) {
                return;
            }
            let jumps = |c: &Call| matches!(c.ask, Ask::Around(at, _) if at == ch);
            let edges = self.view.history.get(&WindowKey(chan(ch)));
            let far = edges.is_some_and(|(_, newer)| *newer != HistoryEdge::End);
            let depth = s.world.channels[&ch].msgs.range(id..).count();
            (depth, far || s.calls.iter().any(jumps))
        };
        if depth >= PAGE || far {
            return self.quiet().await;
        }
        let fresh = self.fresh.entry(ch).or_default();
        *fresh = depth.max(*fresh);
    }

    /// Everything on its way arrives and the client asks until it has
    /// nothing left to ask for; it must stop some time.
    pub async fn quiet(&mut self) {
        let mut asked = 0;
        let mut still = 0;
        for _ in 0..2000 {
            {
                let mut s = self.server.lock();
                // What waits to be written goes out well before what the
                // server gathers for a second or two.
                s.flow();
                s.timers(Instant::now() + Duration::from_secs(5));
                s.flow();
                s.answer_all();
                still = if s.asked == asked { still + 1 } else { 0 };
                asked = s.asked;
            }
            if still > 100 {
                self.fresh.clear();
                return;
            }
            self.settle().await;
            sleep(Duration::from_millis(500)).await;
        }
        panic!("the client never stops asking");
    }

    pub async fn end(self) {
        let _ = self.session.finish(Duration::from_secs(1)).await;
    }
}
