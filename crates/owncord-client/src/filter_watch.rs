//! Notices when a filter in front of the server lets the app through again.
//!
//! The transport knows that a web page answers instead of the server; it
//! hears that this is over only from the next request, and the user may send
//! none. So while it lasts the health route is asked, with growing gaps to
//! give the filter no reason to go on. A picture that a filter answered
//! makes it ask once too: some filters block only pictures.

use std::sync::Arc;
use std::time::Duration;

use owncord_transport::Transport;
use tokio_util::sync::CancellationToken;

/// The gaps between the questions; the last one repeats.
pub(crate) const GAPS: [Duration; 5] = [
    Duration::from_secs(15),
    Duration::from_secs(30),
    Duration::from_secs(60),
    Duration::from_secs(120),
    Duration::from_secs(300),
];

/// Asks a route that needs no sign-in; the transport notes who answered.
async fn ask(transport: &Transport) {
    let _ = transport.get("/api/v1/health", None, Some(4096)).await;
}

/// Runs until `stop`.
pub(crate) async fn run(transport: Arc<Transport>, gaps: &[Duration], stop: CancellationToken) {
    let mut filtered = transport.filtered();
    let watch = async {
        loop {
            // Cancel safety: `wait_for` and `Notify::notified` lose nothing
            // that the next round does not see.
            tokio::select! {
                biased;
                on = async { filtered.wait_for(|on| *on).await.is_ok() } => if !on {
                    return;
                },
                () = transport.media_filtered() => {
                    ask(&transport).await;
                    // Many pictures fail at once: one question covers them.
                    let first = gaps.first().copied().unwrap_or_default();
                    let _ = tokio::time::timeout(first, filtered.wait_for(|on| *on)).await;
                    continue;
                }
            }
            let mut gaps = gaps.iter().copied();
            let mut gap = gaps.next().unwrap_or_default();
            // Cancel safety: `wait_for` loses nothing; a value it missed is
            // still there.
            while tokio::time::timeout(gap, filtered.wait_for(|on| !*on))
                .await
                .is_err()
            {
                gap = gaps.next().unwrap_or(gap);
                ask(&transport).await;
            }
        }
    };
    tokio::select! {
        () = stop.cancelled() => {}
        () = watch => {}
    }
}

#[cfg(test)]
#[expect(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use owncord_transport::{AddrPolicy, PinStore, ServerAddr, TransportOptions};
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

    use super::*;

    /// Edge case: nobody sends anything while the filter blocks; the watch
    /// finds out that it stopped, and asks nothing more after that.
    #[tokio::test]
    async fn the_block_ends_without_another_request() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let asked = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&asked);
        tokio::spawn(async move {
            while let Ok((mut tcp, _)) = listener.accept().await {
                let (status, kind, body) = match count.fetch_add(1, Ordering::SeqCst) {
                    0..3 => ("403 Forbidden", "text/html", "<html>"),
                    _ => ("200 OK", "application/json", "{}"),
                };
                let mut request = [0_u8; 2048];
                let _ = tcp.read(&mut request).await;
                let reply = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = tcp.write_all(reply.as_bytes()).await;
            }
        });
        let policy = AddrPolicy {
            allow_plain_loopback: true,
        };
        let addr = ServerAddr::parse(&address, policy).unwrap();
        let pins = Arc::new(PinStore::new(None));
        let transport = Transport::new(addr, pins, TransportOptions::default()).unwrap();
        let transport = Arc::new(transport);
        let stop = CancellationToken::new();
        let gaps = &[Duration::from_millis(5), Duration::from_millis(10)];
        let watch = run(Arc::clone(&transport), gaps, stop.clone());
        let mut filtered = transport.filtered();
        let user = async {
            // Only a picture was asked for: that alone says nothing about
            // the API, so the watch asks it.
            let picture = transport.get_media("/api/v1/files/a", None, None, 1024);
            assert!(picture.await.is_err());
            let on = tokio::time::timeout(Duration::from_secs(10), filtered.wait_for(|on| *on));
            assert!(on.await.is_ok_and(|r| r.is_ok()));
            let over = filtered.wait_for(|on| !*on);
            let over = tokio::time::timeout(Duration::from_secs(10), over).await;
            assert!(over.is_ok_and(|r| r.is_ok()));
            tokio::time::sleep(Duration::from_millis(60)).await;
            stop.cancel();
        };
        tokio::join!(watch, user);
        assert_eq!(asked.load(Ordering::SeqCst), 4);
    }
}
