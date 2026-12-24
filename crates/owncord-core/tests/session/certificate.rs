//! A certificate that is no longer trusted.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use owncord_core::{ConnectionState, Connector, SessionCommand, TransportConnector};
use owncord_testserver::TlsFake;

use crate::SessionHarness;
use crate::common::{Harness, server};

/// Makes the connection at once and hands it over a moment later.
struct LateDial(TransportConnector, Arc<AtomicUsize>);

impl Connector for LateDial {
    fn connect(
        &self,
    ) -> owncord_core::connection::BoxFuture<
        'static,
        Result<owncord_core::Socket, owncord_transport::TransportError>,
    > {
        let (dial, made) = (self.0.connect(), Arc::clone(&self.1));
        Box::pin(async move {
            let socket = dial.await?;
            made.fetch_add(1, Ordering::SeqCst);
            tokio::time::sleep(Duration::from_millis(300)).await;
            Ok(socket)
        })
    }
}

/// A certificate the user no longer trusts ends the connection made with it,
/// also one not yet in use, which gets no sign-in: the session asks, and goes
/// on after a yes.
#[tokio::test]
async fn a_forgotten_certificate_ends_the_connection_made_with_it() {
    let fake = TlsFake::start(server()).await.unwrap();
    for in_use in [true, false] {
        let (transport, pins) = fake.transport(&fake.fingerprint()).unwrap();
        let made = Arc::new(AtomicUsize::new(0));
        let dial = LateDial(TransportConnector::new(transport.clone()), made.clone());
        let before = fake.server.client_frames("auth").len();
        let mut h = Harness::with(fake.server.clone(), Arc::new(dial), fake.server.history());
        if in_use {
            h.connected().await;
        } else {
            h.until("a connection", Duration::from_secs(10), |_| {
                made.load(Ordering::SeqCst) == 1
            })
            .await;
        }
        pins.forget(transport.addr().key());
        h.handle.command(SessionCommand::CertForgotten).unwrap();
        h.until("the question", Duration::from_secs(10), |h| {
            matches!(h.state(), ConnectionState::Paused(_))
        })
        .await;
        let signed_in = fake.server.client_frames("auth").len() - before;
        assert_eq!(signed_in, usize::from(in_use));
        let ConnectionState::Paused(pending) = h.state() else {
            unreachable!()
        };
        pins.confirm(&pending).unwrap();
        h.handle.command(SessionCommand::ResumeAfterCert).unwrap();
        h.connected().await;
        h.finish().await;
    }
}
