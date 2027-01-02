//! Holding replies back until a test lets them go.

use tokio::sync::watch;

/// Parks calls of one kind until a test releases them.
#[derive(Debug, Default)]
pub(super) struct Gate(watch::Sender<Held>);

#[derive(Debug, Default)]
struct Held {
    /// Calls still to park.
    next: u32,
    /// Calls parked now.
    parked: u32,
    /// The releases so far.
    releases: u64,
}

/// A parked call, until the release after `releases`.
#[must_use = "the call goes on parked until it waits"]
pub(super) struct Parked {
    releases: u64,
}

impl Gate {
    /// Parks the next `times` calls.
    pub(super) fn hold(&self, times: u32) {
        self.0.send_modify(|h| h.next = times);
    }

    /// Lets every parked call go on; later ones pass at once.
    pub(super) fn release(&self) {
        self.0.send_modify(|h| {
            h.next = 0;
            h.releases += 1;
        });
    }

    /// How many calls are parked now.
    pub(super) fn parked(&self) -> u32 {
        self.0.borrow().parked
    }

    /// A call came: what it has to [`Gate::wait`] for, if it parks.
    pub(super) fn take(&self) -> Option<Parked> {
        let mut taken = None;
        self.0.send_if_modified(|h| {
            if h.next > 0 {
                h.next -= 1;
                h.parked += 1;
                taken = Some(Parked {
                    releases: h.releases,
                });
            }
            false
        });
        taken
    }

    /// Returns when the call may go on.
    pub(super) async fn wait(&self, call: Option<Parked>) {
        let Some(call) = call else {
            return;
        };
        let mut held = self.0.subscribe();
        let _ = held.wait_for(|h| h.releases > call.releases).await;
        self.0.send_modify(|h| h.parked -= 1);
    }
}
