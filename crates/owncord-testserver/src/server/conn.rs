//! One connection to the fake: the socket it came over, what the server
//! tells its task, and the task that reads and writes it.

use owncord_transport::test_support::ServerWs;
use serde_json::Value;
use tokio::sync::mpsc;

use super::FakeServer;
use crate::mem::{MemFrame, MemServerEnd};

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

impl FakeServer {
    pub(super) fn on_client(&self, conn: u64, text: &str) {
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

pub(super) async fn serve(
    server: FakeServer,
    id: u64,
    mut conn: ServerConn,
    mut rx: mpsc::Receiver<Out>,
) {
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
                        match conn {
                            ServerConn::Tls(ws) => (*ws).close(code).await,
                            ServerConn::Mem(m) => drop(m.tx.send(MemFrame::Close(code)).await),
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
            MemFrame::Close(_) => None,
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
