//! An in-memory socket and connector for session tests under paused tokio
//! time. Real sockets cannot be used there: with the clock paused, tokio
//! advances time whenever every task waits, including while a real socket
//! waits for bytes, so I/O deadlines fire early (G-120).

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use owncord_core::connection::BoxFuture;
use owncord_core::{Connector, FrameReader, FrameWriter, Socket};
use owncord_transport::{TransportError, WsEvent};
use tokio::sync::mpsc;

use crate::server::{FakeServer, ServerConn};

/// Frames queued per direction of an in-memory socket.
pub const MEM_QUEUE: usize = 4096;
const WRITE_DEADLINE: Duration = Duration::from_secs(10);

/// What travels over an in-memory socket.
#[derive(Debug)]
pub enum MemFrame {
    /// A text frame.
    Text(String),
    /// A WebSocket protocol ping or pong (liveness only).
    Ping,
    /// The server closes the connection with this code.
    Close(u16),
}

/// The client's read half.
#[derive(Debug)]
pub struct MemReader {
    rx: mpsc::Receiver<MemFrame>,
    _open: OpenHalf,
}

/// Counts a socket half of a connector while it exists.
#[derive(Debug)]
struct OpenHalf(Arc<AtomicUsize>);

impl OpenHalf {
    fn new(count: &Arc<AtomicUsize>) -> Self {
        count.fetch_add(1, Ordering::SeqCst);
        Self(Arc::clone(count))
    }
}

impl Drop for OpenHalf {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

impl FrameReader for MemReader {
    fn next(&mut self) -> BoxFuture<'_, Result<WsEvent, TransportError>> {
        // mpsc::Receiver::recv is cancel-safe.
        Box::pin(async move {
            Ok(match self.rx.recv().await {
                Some(MemFrame::Text(t)) => WsEvent::Text(t),
                Some(MemFrame::Ping) => WsEvent::Activity,
                Some(MemFrame::Close(code)) => WsEvent::Closed { code: Some(code) },
                None => WsEvent::Closed { code: None },
            })
        })
    }
}

/// The client's write half.
#[derive(Debug)]
pub struct MemWriter {
    tx: mpsc::Sender<MemFrame>,
    stalled: Arc<AtomicBool>,
    _open: OpenHalf,
}

impl MemWriter {
    /// Returns once the connector's writes are not stalled.
    async fn wait_unstalled(&self) {
        while self.stalled.load(Ordering::SeqCst) {
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
    }
}

impl FrameWriter for MemWriter {
    fn send_text(&mut self, text: String) -> BoxFuture<'_, Result<(), TransportError>> {
        Box::pin(async move {
            self.wait_unstalled().await;
            match tokio::time::timeout(WRITE_DEADLINE, self.tx.send(MemFrame::Text(text))).await {
                Ok(Ok(())) => Ok(()),
                Ok(Err(_)) => Err(TransportError::Closed),
                Err(_) => Err(TransportError::Timeout(owncord_transport::Phase::WsSend)),
            }
        })
    }

    fn ping(&mut self) -> BoxFuture<'_, Result<(), TransportError>> {
        Box::pin(async move {
            self.wait_unstalled().await;
            // A server that answers pings answers through its own queue; the
            // fake counts pings as activity when it is not frozen.
            self.tx
                .send(MemFrame::Ping)
                .await
                .map_err(|_| TransportError::Closed)
        })
    }

    fn close(self: Box<Self>) -> BoxFuture<'static, Result<(), TransportError>> {
        Box::pin(async move {
            self.wait_unstalled().await;
            drop(self);
            Ok(())
        })
    }
}

/// The server's end of an in-memory socket.
#[derive(Debug)]
pub struct MemServerEnd {
    /// Frames from the client.
    pub rx: mpsc::Receiver<MemFrame>,
    /// Frames to the client.
    pub tx: mpsc::Sender<MemFrame>,
}

/// Dials the fake server in memory.
#[derive(Debug, Clone)]
pub struct MemConnector {
    server: FakeServer,
    fail_next: Arc<AtomicUsize>,
    full_next: Arc<Mutex<Option<Duration>>>,
    dials: Arc<AtomicUsize>,
    dial_times: Arc<Mutex<Vec<tokio::time::Instant>>>,
    stalled: Arc<AtomicBool>,
    open: Arc<AtomicUsize>,
}

impl MemConnector {
    /// A connector to `server`.
    pub fn new(server: FakeServer) -> Self {
        Self {
            server,
            fail_next: Arc::new(AtomicUsize::new(0)),
            full_next: Arc::default(),
            dials: Arc::new(AtomicUsize::new(0)),
            dial_times: Arc::new(Mutex::new(Vec::new())),
            stalled: Arc::new(AtomicBool::new(false)),
            open: Arc::new(AtomicUsize::new(0)),
        }
    }

    /// Reader and writer halves of this connector's sockets that still
    /// exist (a half is dropped when the task that owns it ends).
    pub fn open_halves(&self) -> usize {
        self.open.load(Ordering::SeqCst)
    }

    /// While set, every write, ping and close on this connector's sockets
    /// waits (a writer stuck on a dead peer).
    pub fn stall_writes(&self, stalled: bool) {
        self.stalled.store(stalled, Ordering::SeqCst);
    }

    /// The next `n` dials fail with a connect error (the network is down).
    pub fn fail_next_dials(&self, n: usize) {
        self.fail_next.store(n, Ordering::SeqCst);
    }

    /// The next dial is refused because the server is full, with this
    /// `Retry-After`.
    pub fn refuse_next_dial_full(&self, retry_after: Duration) {
        *self
            .full_next
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(retry_after);
    }

    /// Dials so far.
    pub fn dials(&self) -> usize {
        self.dials.load(Ordering::SeqCst)
    }

    /// When each dial started (tokio time).
    pub fn dial_times(&self) -> Vec<tokio::time::Instant> {
        self.dial_times
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

impl Connector for MemConnector {
    fn connect(&self) -> BoxFuture<'static, Result<Socket, TransportError>> {
        let server = self.server.clone();
        let fail = Arc::clone(&self.fail_next);
        let full = self
            .full_next
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        let stalled = Arc::clone(&self.stalled);
        let open = Arc::clone(&self.open);
        self.dials.fetch_add(1, Ordering::SeqCst);
        self.dial_times
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(tokio::time::Instant::now());
        Box::pin(async move {
            if let Some(retry_after) = full {
                return Err(TransportError::Busy { retry_after });
            }
            if fail
                .try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1))
                .is_ok()
            {
                return Err(TransportError::Connect);
            }
            let (c2s_tx, c2s_rx) = mpsc::channel(MEM_QUEUE);
            let (s2c_tx, s2c_rx) = mpsc::channel(MEM_QUEUE);
            server.attach(ServerConn::Mem(MemServerEnd {
                rx: c2s_rx,
                tx: s2c_tx,
            }));
            Ok((
                Box::new(MemReader {
                    rx: s2c_rx,
                    _open: OpenHalf::new(&open),
                }) as Box<dyn FrameReader>,
                Box::new(MemWriter {
                    tx: c2s_tx,
                    stalled,
                    _open: OpenHalf::new(&open),
                }) as Box<dyn FrameWriter>,
            ))
        })
    }
}
