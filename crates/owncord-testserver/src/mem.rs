//! An in-memory socket and connector for session tests under paused tokio
//! time. Real sockets cannot be used there: with the clock paused, tokio
//! advances time whenever every task waits, including while a real socket
//! waits for bytes, so I/O deadlines fire early (G-120).

use std::sync::atomic::{AtomicUsize, Ordering};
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
}

/// The client's read half.
#[derive(Debug)]
pub struct MemReader {
    rx: mpsc::Receiver<MemFrame>,
}

impl FrameReader for MemReader {
    fn next(&mut self) -> BoxFuture<'_, Result<WsEvent, TransportError>> {
        // mpsc::Receiver::recv is cancel-safe.
        Box::pin(async move {
            Ok(match self.rx.recv().await {
                Some(MemFrame::Text(t)) => WsEvent::Text(t),
                Some(MemFrame::Ping) => WsEvent::Activity,
                None => WsEvent::Closed { code: None },
            })
        })
    }
}

/// The client's write half.
#[derive(Debug)]
pub struct MemWriter {
    tx: mpsc::Sender<MemFrame>,
}

impl FrameWriter for MemWriter {
    fn send_text(&mut self, text: String) -> BoxFuture<'_, Result<(), TransportError>> {
        Box::pin(async move {
            match tokio::time::timeout(WRITE_DEADLINE, self.tx.send(MemFrame::Text(text))).await {
                Ok(Ok(())) => Ok(()),
                Ok(Err(_)) => Err(TransportError::Closed),
                Err(_) => Err(TransportError::Timeout(owncord_transport::Phase::WsSend)),
            }
        })
    }

    fn ping(&mut self) -> BoxFuture<'_, Result<(), TransportError>> {
        Box::pin(async move {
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
    dials: Arc<AtomicUsize>,
    dial_times: Arc<Mutex<Vec<tokio::time::Instant>>>,
}

impl MemConnector {
    /// A connector to `server`.
    pub fn new(server: FakeServer) -> Self {
        Self {
            server,
            fail_next: Arc::new(AtomicUsize::new(0)),
            dials: Arc::new(AtomicUsize::new(0)),
            dial_times: Arc::new(Mutex::new(Vec::new())),
        }
    }

    /// The next `n` dials fail with a connect error (the network is down).
    pub fn fail_next_dials(&self, n: usize) {
        self.fail_next.store(n, Ordering::SeqCst);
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
        self.dials.fetch_add(1, Ordering::SeqCst);
        self.dial_times
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(tokio::time::Instant::now());
        Box::pin(async move {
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
                Box::new(MemReader { rx: s2c_rx }) as Box<dyn FrameReader>,
                Box::new(MemWriter { tx: c2s_tx }) as Box<dyn FrameWriter>,
            ))
        })
    }
}
