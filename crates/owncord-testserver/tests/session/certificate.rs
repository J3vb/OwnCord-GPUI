//! A session and the certificate of its server.

use std::sync::atomic::AtomicUsize;

use super::*;

/// While the session waits for the user to confirm a changed
/// certificate, a resync waiting for room in the voice queue is sent as
/// soon as there is room, with no other command to wake the session.
#[tokio::test]
async fn a_waiting_resync_is_sent_while_paused_for_a_certificate() {
    let fake = TlsFake::start(server()).await.unwrap();
    let (transport, _pins) = fake
        .transport(&owncord_transport::fingerprint_hex(
            b"a different certificate",
        ))
        .unwrap();
    let mut h = Harness::with_opts(
        fake.server.clone(),
        Arc::new(TransportConnector::new(transport)),
        fake.server.history(),
        |_| {},
        1,
    );
    h.until("paused", Duration::from_secs(10), |h| {
        matches!(h.state(), ConnectionState::Paused(_))
    })
    .await;
    // The first fills the queue; the second waits for room.
    h.handle.command(SessionCommand::VoiceResync).unwrap();
    h.handle.command(SessionCommand::VoiceResync).unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    for n in 0..2 {
        let sig = tokio::time::timeout(Duration::from_secs(5), h.voice.recv())
            .await
            .unwrap_or_else(|_| panic!("resync {n}"))
            .unwrap();
        assert!(matches!(sig, VoiceSignal::Resync { .. }), "{sig:?}");
    }
    h.finish().await;
}

/// The real transport: TLS with a pinned rcgen certificate, then a pin
/// change pauses the session until the user confirms.
#[tokio::test]
async fn real_tls_connect_and_pin_change_pause() {
    let fake = TlsFake::start(server()).await.unwrap();
    let a = fake.server.post(1, 2, "over tls");
    let (transport, _pins) = fake.transport(&fake.fingerprint()).unwrap();
    let mut h = Harness::with(
        fake.server.clone(),
        Arc::new(TransportConnector::new(transport)),
        fake.server.history(),
    );
    h.connected().await;
    h.window(1, &[a]).await;
    let b = fake.server.post(1, 2, "live");
    h.window(1, &[a, b]).await;
    h.finish().await;

    // A different pin: the handshake is refused before any byte and the
    // session pauses for the user's decision.
    let (transport, pins) = fake
        .transport(&owncord_transport::fingerprint_hex(
            b"a different certificate",
        ))
        .unwrap();
    let mut h = Harness::with(
        fake.server.clone(),
        Arc::new(TransportConnector::new(transport)),
        fake.server.history(),
    );
    h.until("paused", Duration::from_secs(10), |h| {
        matches!(h.state(), ConnectionState::Paused(_))
    })
    .await;
    let ConnectionState::Paused(pending) = h.state() else {
        unreachable!()
    };
    assert_eq!(pending.fingerprint(), fake.fingerprint());
    pins.confirm(&pending).unwrap();
    h.handle.command(SessionCommand::ResumeAfterCert).unwrap();
    h.connected().await;
    h.finish().await;
}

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
