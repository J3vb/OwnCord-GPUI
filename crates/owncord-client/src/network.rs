//! Tells every session when this computer has a network again, so none sits
//! out a long wait before its next try, and a connection that died unseen
//! is noticed soon (`docs/architecture/04-state.md` section 4.5, D-520).

use std::time::Duration;

use owncord_core::SessionCommand;
use owncord_platform::network::NetworkWatch;
use tokio::sync::watch;

use crate::client::ClientHandle;

/// When the sessions are told after an address arrived. The way out (a route,
/// the name server) can come a moment after the address, so a first try that
/// failed gets a second one.
const TELL_AFTER: [Duration; 2] = [Duration::from_secs(1), Duration::from_secs(4)];

impl ClientHandle {
    /// Follows the system's network until dropped; returns at once where the
    /// system cannot be asked. Runs on tokio.
    pub async fn follow_network(self) {
        let (tx, back) = watch::channel(());
        let told = move || {
            tx.send_replace(());
        };
        let system = move || NetworkWatch::start(told);
        let Ok(Some(_system)) = tokio::task::spawn_blocking(system).await else {
            return;
        };
        follow(back, || {
            tracing::info!("the network is back");
            self.tell_every_session(|| SessionCommand::NetworkUp);
        })
        .await;
    }
}

/// Runs `tell` after each of [`TELL_AFTER`] once `back` says so. What comes
/// meanwhile starts one more round.
async fn follow(mut back: watch::Receiver<()>, tell: impl Fn()) {
    while back.changed().await.is_ok() {
        for wait in TELL_AFTER {
            tokio::time::sleep(wait).await;
            tell();
        }
    }
}

#[cfg(test)]
#[expect(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    use tokio::time::Instant;

    /// The seconds at which the sessions are told, for a network that comes
    /// back at each of `at` seconds.
    async fn told(at: &[u64]) -> Vec<u64> {
        let start = Instant::now();
        let (tx, back) = watch::channel(());
        let (told, tell_at) = (RefCell::new(Vec::new()), at.to_vec());
        let system = async move {
            for s in tell_at {
                tokio::time::sleep_until(start + Duration::from_secs(s)).await;
                let _ = tx.send(());
            }
        };
        let follow = follow(back, || told.borrow_mut().push(start.elapsed().as_secs()));
        tokio::join!(system, follow);
        told.into_inner()
    }

    #[tokio::test(start_paused = true)]
    async fn a_network_that_is_back_is_told_twice() {
        assert_eq!(told(&[10]).await, [11, 15]);
    }

    /// IPv4, IPv6 and a VPN bring their addresses one after the other.
    #[tokio::test(start_paused = true)]
    async fn addresses_that_come_together_are_told_together() {
        assert_eq!(told(&[10, 10, 12, 13]).await, [11, 15, 16, 20]);
        assert_eq!(told(&[]).await, [0; 0]);
    }
}
