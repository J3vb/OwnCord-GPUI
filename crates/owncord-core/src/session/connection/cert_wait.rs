//! The wait while the server shows another certificate than the pinned one
//! (TLS-5): the user decides, or the pinned certificate comes back.

use std::sync::Arc;
use std::time::Duration;

use owncord_transport::{PendingCert, TransportError};
use tokio::time::{Instant, sleep_until};

use crate::session::{ConnectionState, SessionCommand, Task};

/// How often a paused session looks whether the pinned certificate is back.
/// The sign-in page of a guest network shows its own certificate until it is
/// passed, and nothing says when that was.
const CERT_RECHECK: Duration = Duration::from_secs(60);

/// What ended a wait on a paused session.
enum CertWait {
    /// The session stops.
    Stopped,
    /// The user accepted the certificate.
    Answered,
    /// The network or the user came back, or [`CERT_RECHECK`] is over.
    LookAgain,
}

impl Task {
    /// Stands still on `pending` until it is accepted or the pinned
    /// certificate is back. `true`: dial the usual way; `false`: the session
    /// stops. The state stays `Paused` while it looks, so the question to the
    /// user stays open too.
    pub(in crate::session) async fn settle_cert(&mut self, mut pending: PendingCert) -> bool {
        self.set_state(ConnectionState::Paused(pending.clone()));
        loop {
            match self.wait_for_cert().await {
                CertWait::Stopped => return false,
                CertWait::Answered => return true,
                CertWait::LookAgain => {}
            }
            let connector = Arc::clone(&self.connector);
            self.dialled_ms = self.clock.now_ms();
            let Some((dialled, redial)) = self.serve_dial(connector.connect()).await else {
                return false;
            };
            match dialled {
                // It was given up after a sleep, or the certificate is back.
                None | Some(Ok(_)) => return true,
                // Accepted, or the network came back, while this dial ran.
                Some(Err(_)) if redial => return true,
                Some(Err(TransportError::PinRejected(shown))) if shown != pending => {
                    pending = shown;
                    self.set_state(ConnectionState::Paused(pending.clone()));
                }
                Some(Err(_)) => {}
            }
        }
    }

    async fn wait_for_cert(&mut self) -> CertWait {
        let look = Instant::now() + CERT_RECHECK;
        loop {
            self.follow_access(None);
            // A clone, so the `reserve` arm does not borrow `self`.
            let voice_room = self.voice_tx.clone();
            let backlog = self.voice_backlog();
            let calls_at = self.calls_due();
            // Cancel safety: every arm is cancel-safe (token, sleep,
            // mpsc/watch receive, `Sender::reserve`, which only loses its
            // place in the queue); sends happen in the arm bodies only.
            tokio::select! {
                biased;
                () = self.stop.cancelled() => return CertWait::Stopped,
                () = sleep_until(look) => return CertWait::LookAgain,
                () = sleep_until(calls_at.unwrap_or(look)), if calls_at.is_some() => {
                    self.calls_tick(None);
                }
                cmd = self.commands.recv() => match cmd {
                    Some(SessionCommand::ResumeAfterCert) => return CertWait::Answered,
                    Some(SessionCommand::NetworkUp) => return CertWait::LookAgain,
                    Some(SessionCommand::Woke { asleep }) => {
                        self.woke(asleep);
                        return CertWait::LookAgain;
                    }
                    Some(SessionCommand::Away(away)) => {
                        let back = self.user_away && !away;
                        self.handle_command(SessionCommand::Away(away), None);
                        if back {
                            return CertWait::LookAgain;
                        }
                    }
                    Some(c) => self.handle_command(c, None),
                    None => return CertWait::Stopped,
                },
                changed = self.panes.changed(), if self.panes_open => self.on_panes(changed, None),
                Some((ticket, result)) = self.history_rx.recv() => self.finish_fetch(ticket, result, false),
                Some((ticket, result)) = self.page_rx.recv() => self.finish_page(ticket, result),
                Some(done) = self.dm_rx.recv() => self.finish_dm(done),
                Some(read) = self.lists_rx.recv() => self.finish_list_read(read),
                Some(r) = self.act_rx.recv() => self.on_act_result(r),
                permit = voice_room.reserve(), if backlog => self.on_voice_room(permit),
            }
        }
    }
}
