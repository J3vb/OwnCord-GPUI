//! The one harness the session suites drive: a `ServerSession` against the
//! scripted fake server, with the view built from its deltas and the other
//! ends of its queues. A suite starts it with [`Harness::spawn`], changes
//! what it needs of the `SessionParams` in the closure, and adds its own
//! reads and actions in a trait of its own.

#![allow(dead_code, reason = "each suite is its own binary and uses a part")]

pub mod device;

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use owncord_core::connection::BoxFuture;
use owncord_core::{
    AlertSink, CallEvent, ConnectionState, DeltaView, LiveAlert, ServerSession, SessionConfig,
    SessionHandle, SessionParams, SharedAccumulator, VisiblePanes, VoiceSignal, WarmSink,
    WarmStart,
};
use owncord_proto::{ChannelId, SessionId, WsErrorCode};
use owncord_testserver::{FakeServer, ManualClock, MemConnector};
use secrecy::SecretString;
use tokio::sync::{mpsc, watch};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

pub const TOKEN: &str = "device-a";
pub const ME: i64 = 7;
/// Where the session's wall clock starts.
pub const NOW: u64 = 1_800_000_000_000;

pub fn ch(id: i64) -> ChannelId {
    ChannelId::new(id).unwrap()
}

/// A fake server with the viewer's account.
pub fn server() -> FakeServer {
    let s = FakeServer::new();
    s.add_account(TOKEN, ME, "me");
    s
}

/// The panes of a focused window at the bottom of channel 1.
pub fn panes() -> VisiblePanes {
    VisiblePanes {
        session_id: SessionId::new(1),
        main_channel: Some(ch(1)),
        window_focused: true,
        main_at_bottom: true,
        ..VisiblePanes::default()
    }
}

/// Records the alerts the session offers.
#[derive(Default)]
pub struct Collect(Mutex<Vec<LiveAlert>>);

impl AlertSink for Collect {
    fn offer(&self, _session: SessionId, alert: LiveAlert) {
        self.0.lock().unwrap().push(alert);
    }
}

impl Collect {
    pub fn messages(&self) -> Vec<i64> {
        self.0
            .lock()
            .unwrap()
            .iter()
            .filter_map(|a| match a {
                LiveAlert::Message(m) => Some(m.id.get()),
                _ => None,
            })
            .collect()
    }

    pub fn activity(&self) -> Vec<(i64, i64)> {
        self.0
            .lock()
            .unwrap()
            .iter()
            .filter_map(|a| match a {
                LiveAlert::Activity(e) => Some(e.to_vec()),
                _ => None,
            })
            .flatten()
            .map(|e| (e.channel_id.get(), e.message_id.get()))
            .collect()
    }

    pub fn mentions(&self) -> Vec<(i64, u32, u32)> {
        self.0
            .lock()
            .unwrap()
            .iter()
            .filter_map(|a| match a {
                LiveAlert::MentionCount {
                    channel,
                    previous,
                    count,
                } => Some((channel.get(), *previous, *count)),
                _ => None,
            })
            .collect()
    }

    /// Why each refused custom status was refused.
    pub fn refused(&self) -> Vec<Option<WsErrorCode>> {
        self.0
            .lock()
            .unwrap()
            .iter()
            .filter_map(|a| match a {
                LiveAlert::CustomStatusRefused(code) => Some(*code),
                _ => None,
            })
            .collect()
    }

    /// The call events so far: `true` for a call that began to ring.
    pub fn calls(&self) -> Vec<(bool, i64)> {
        self.0
            .lock()
            .unwrap()
            .iter()
            .filter_map(|a| match a {
                LiveAlert::Call(CallEvent::Ringing(c)) => Some((true, c.channel.get())),
                LiveAlert::Call(CallEvent::Missed(c) | CallEvent::Replaced(c)) => {
                    Some((false, c.channel.get()))
                }
                _ => None,
            })
            .collect()
    }
}

/// Records warm-start saves; the first `fail` of them report a failed write.
#[derive(Default)]
pub struct Saves(Mutex<Vec<WarmStart>>, pub AtomicU32);

impl Saves {
    pub fn all(&self) -> Vec<WarmStart> {
        self.0.lock().unwrap().clone()
    }
}

impl WarmSink for Saves {
    fn save(&self, warm: WarmStart) -> BoxFuture<'static, bool> {
        self.0.lock().unwrap().push(warm);
        let ok = self
            .1
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1))
            .is_err();
        Box::pin(async move { ok })
    }
}

pub struct Harness {
    pub server: FakeServer,
    /// The in-memory connection, when the suite wants to cut or fail it.
    pub conn: Option<MemConnector>,
    pub session: Option<ServerSession>,
    pub handle: SessionHandle,
    pub acc: Arc<SharedAccumulator>,
    pub view: DeltaView,
    pub voice: mpsc::Receiver<VoiceSignal>,
    pub panes: watch::Sender<VisiblePanes>,
    pub clock: ManualClock,
    /// What `alerts` was given, for a suite that sets one.
    pub alerts: Arc<Collect>,
    /// What `warm` saved, for a suite that sets one.
    pub saves: Arc<Saves>,
}

impl Harness {
    /// Spawns a session of `server`, in memory, with a voice queue of
    /// `voice_cap`. `edit` changes the parameters before the spawn.
    pub fn spawn(
        server: FakeServer,
        initial: VisiblePanes,
        voice_cap: usize,
        edit: impl FnOnce(&mut SessionParams),
    ) -> Self {
        let acc = Arc::new(SharedAccumulator::new(|| {}));
        let (voice_tx, voice) = mpsc::channel(voice_cap);
        let (panes, panes_rx) = watch::channel(initial);
        let clock = ManualClock::new(NOW);
        let mut params = SessionParams {
            session_id: SessionId::new(1).unwrap(),
            token: SecretString::from(TOKEN),
            identity_public_key: None,
            config: SessionConfig::default(),
            connector: Arc::new(MemConnector::new(server.clone())),
            history: server.history(),
            dms: server.dms(),
            assets: server.assets(),
            profile_source: server.profile(),
            privacy_source: server.privacy(),
            channels_source: server.channel_routes(),
            warm: None,
            unsent: None,
            clock: Arc::new(clock.clone()),
            sink: acc.clone(),
            alerts: None,
            voice: voice_tx,
            panes: panes_rx,
            first_sign_in: false,
            leave_owed: false,
            rng_seed: Some(42),
            parent: CancellationToken::new(),
        };
        edit(&mut params);
        let session = ServerSession::spawn(params);
        Self {
            server,
            conn: None,
            handle: session.handle(),
            session: Some(session),
            acc,
            view: DeltaView::default(),
            voice,
            panes,
            clock,
            alerts: Arc::default(),
            saves: Arc::default(),
        }
    }

    pub fn conn(&self) -> &MemConnector {
        self.conn.as_ref().unwrap()
    }

    /// Applies everything pending to the view.
    pub fn pump(&mut self) {
        let groups = self.acc.take_all();
        self.view.apply_all(groups.iter());
    }

    pub fn state(&self) -> ConnectionState {
        self.handle.state().borrow().clone()
    }

    pub fn is_connected(&self) -> bool {
        matches!(self.state(), ConnectionState::Connected { .. })
    }

    /// Runs the session until `f` holds, for at most `limit`.
    pub async fn wait(
        &mut self,
        what: &str,
        limit: Duration,
        mut f: impl FnMut(&mut Self) -> bool,
    ) {
        let end = Instant::now() + limit;
        loop {
            if f(self) {
                return;
            }
            assert!(
                Instant::now() < end,
                "timed out waiting for {what}; state {:?}",
                self.state()
            );
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    pub async fn finish(&mut self) {
        let s = self.session.take().unwrap();
        let _ = s.finish(Duration::from_secs(2)).await;
    }
}
