//! This device gets signed in by one that is signed in: it shows a code, or
//! scans the one the other shows, then shows the number the other asks for,
//! and collects its session. The steps run as an attempt of [`SignIns`](crate::flow::SignIns), which holds the
//! secret; the screen gets a [`PhoneStep`].

use std::time::Duration;

use owncord_proto::payloads::{DeviceCodeClaimed, DeviceCodeOpened, DeviceCodeOutcome};
use owncord_transport::ServerAddr;
use secrecy::SecretString;
use tokio::time::Instant;

use super::{AFTER_SCAN, Failure, QrText, failure_of, host_of, wait_for};
use crate::flow::FlowError;
use crate::signin::SignedIn;

/// What the sign-in screen shows while another device signs this one in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PhoneStep {
    /// A code to scan.
    Code {
        /// What the QR code holds.
        text: QrText,
        /// The server it is for.
        host: String,
        /// How long it can be scanned.
        lasts: Duration,
    },
    /// The phone scanned it and asks for this number.
    Number(PhoneNumber),
    /// A scanned code was taken. The user first says that this is their
    /// account; then the number shows and the wait starts.
    Confirm {
        /// The account, and the number for after the answer.
        number: PhoneNumber,
        /// The server it is on.
        host: String,
    },
    /// The time is up, or the server knows the request no more.
    Over,
}

/// The number to type on the other device. `Debug` hides it.
#[derive(Clone, PartialEq, Eq)]
pub struct PhoneNumber {
    /// Two digits.
    pub number: String,
    /// The account the other device is signed in to.
    pub username: String,
}

impl std::fmt::Debug for PhoneNumber {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PhoneNumber([redacted])")
    }
}

/// A request that waits for a phone.
#[derive(Clone)]
pub(crate) struct Waiting {
    secret: SecretString,
    until: Instant,
    /// The question asked now is the last one.
    last: bool,
    number_shown: bool,
    /// The wait before the next question.
    next: Duration,
}

/// Where the wait for the phone led.
pub(crate) enum Answer {
    /// Something to show; the wait goes on after a number.
    Show(PhoneStep),
    /// Signed in, as this username.
    SignedIn(String, SignedIn),
    /// The sign-in was not approved.
    NotApproved,
    /// The server said why not, or could not be asked.
    Failed(FlowError),
}

impl Waiting {
    /// The wait for a request the server just opened, and the code to show.
    pub(crate) fn start(opened: DeviceCodeOpened, addr: &ServerAddr) -> (Self, PhoneStep) {
        let host = host_of(addr);
        let lasts = Duration::from_secs(opened.expires_in.into());
        let code = PhoneStep::Code {
            text: QrText::to_sign_in(&host, &opened.code),
            host,
            lasts,
        };
        let waiting = Self {
            secret: opened.secret,
            until: Instant::now() + lasts,
            last: false,
            number_shown: false,
            next: wait_for(None),
        };
        (waiting, code)
    }

    /// The wait for a PC whose code was scanned at the server `addr`, and
    /// the question for the user.
    pub(crate) fn claimed(claimed: DeviceCodeClaimed, addr: &ServerAddr) -> (Self, PhoneStep) {
        let DeviceCodeClaimed {
            secret,
            number,
            username,
        } = claimed;
        let waiting = Self {
            secret,
            until: Instant::now() + AFTER_SCAN,
            last: false,
            number_shown: true,
            next: wait_for(None),
        };
        let number = PhoneNumber { number, username };
        let host = host_of(addr);
        (waiting, PhoneStep::Confirm { number, host })
    }

    /// Waits until it is time to ask; the secret to ask with, or `None` when
    /// the time is up. It asks once more when the time is up, for a phone
    /// that was just in time.
    pub(crate) async fn turn(&mut self) -> Option<SecretString> {
        if self.last {
            return None;
        }
        tokio::time::sleep(self.next).await;
        self.last = Instant::now() >= self.until;
        Some(self.secret.clone())
    }

    /// Takes in what the server said; `None` to ask again.
    pub(crate) fn heard(&mut self, answer: Result<DeviceCodeOutcome, FlowError>) -> Option<Answer> {
        self.next = wait_for(None);
        let e = match answer {
            Ok(DeviceCodeOutcome::Waiting) => return None,
            Ok(DeviceCodeOutcome::Confirm { number, username }) => {
                if self.number_shown {
                    return None;
                }
                self.number_shown = true;
                self.until = Instant::now() + AFTER_SCAN;
                self.last = false;
                let number = PhoneNumber { number, username };
                return Some(Answer::Show(PhoneStep::Number(number)));
            }
            Ok(DeviceCodeOutcome::SignedIn { token, user }) => {
                let username = user.username.clone();
                let signed = SignedIn {
                    token,
                    user: Some(user),
                    recovery_codes_remaining: None,
                    kept: false,
                    unasked: false,
                };
                return Some(Answer::SignedIn(username, signed));
            }
            Ok(DeviceCodeOutcome::Refused) => return Some(Answer::NotApproved),
            Err(e) => e,
        };
        let failure = match &e {
            FlowError::Transport(error) | FlowError::Refused { error, .. } => failure_of(error),
            _ => Failure::Broken,
        };
        match failure {
            Failure::Again => {
                self.next = wait_for(e.said().and_then(|s| s.retry_after));
                None
            }
            Failure::Gone => Some(Answer::Show(PhoneStep::Over)),
            Failure::Refused | Failure::Broken => Some(Answer::Failed(e)),
        }
    }
}

#[cfg(test)]
#[expect(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]
mod tests {
    use owncord_transport::{AddrPolicy, TransportError};

    use super::*;

    fn opened(lasts: u32) -> Waiting {
        let addr = ServerAddr::parse("chat.example.com", AddrPolicy::default()).unwrap();
        let opened = DeviceCodeOpened {
            code: "code".into(),
            secret: "secret".into(),
            expires_in: lasts,
        };
        Waiting::start(opened, &addr).0
    }

    fn confirm() -> Result<DeviceCodeOutcome, FlowError> {
        Ok(DeviceCodeOutcome::Confirm {
            number: "42".into(),
            username: "alex".into(),
        })
    }

    fn http(status: u16) -> Result<DeviceCodeOutcome, FlowError> {
        Err(FlowError::Transport(TransportError::Http {
            status,
            api_code: None,
        }))
    }

    /// A code nobody scans ends with its time; one that was scanned gives
    /// the two devices their own time.
    #[tokio::test(start_paused = true)]
    async fn the_wait_ends_by_itself() {
        let mut waiting = opened(5);
        let start = Instant::now();
        for _ in 0..3 {
            assert!(waiting.turn().await.is_some());
            assert!(waiting.heard(Ok(DeviceCodeOutcome::Waiting)).is_none());
        }
        assert_eq!(start.elapsed(), Duration::from_secs(6));
        assert!(waiting.turn().await.is_none());

        // The last question finds a phone that scanned just in time.
        let mut waiting = opened(1);
        assert!(waiting.turn().await.is_some());
        assert!(matches!(
            waiting.heard(confirm()),
            Some(Answer::Show(PhoneStep::Number(n))) if n.number == "42" && n.username == "alex"
        ));
        let start = Instant::now();
        while waiting.turn().await.is_some() {
            assert!(waiting.heard(confirm()).is_none(), "the number shows once");
        }
        assert_eq!(start.elapsed(), AFTER_SCAN);
    }

    /// The number of a scanned code is known from the start: the answers
    /// that repeat it say nothing new, and the time runs from the scan.
    #[tokio::test(start_paused = true)]
    async fn a_scanned_code_waits_for_the_approval_only() {
        let addr = ServerAddr::parse("Chat.Example.com", AddrPolicy::default()).unwrap();
        let claimed = DeviceCodeClaimed {
            secret: "secret".into(),
            number: "42".into(),
            username: "alex".into(),
        };
        let (mut waiting, step) = Waiting::claimed(claimed, &addr);
        assert!(matches!(
            step,
            PhoneStep::Confirm { number: n, host }
                if n.number == "42" && n.username == "alex" && host == "chat.example.com"
        ));
        let start = Instant::now();
        while waiting.turn().await.is_some() {
            assert!(waiting.heard(confirm()).is_none(), "the number is known");
        }
        assert_eq!(start.elapsed(), AFTER_SCAN);
    }

    /// A lost connection or a busy server says nothing about the sign-in:
    /// the wait goes on, as long as the server asks.
    #[tokio::test(start_paused = true)]
    async fn only_an_answer_about_the_request_ends_it() {
        let mut waiting = opened(120);
        for e in [
            Err(FlowError::Transport(TransportError::Closed)),
            http(429),
            http(500),
        ] {
            assert!(waiting.heard(e).is_none());
        }
        assert!(
            waiting
                .heard(Err(crate::test_support::busy_server(20)))
                .is_none()
        );
        let start = Instant::now();
        waiting.turn().await;
        assert_eq!(start.elapsed(), Duration::from_secs(20));

        assert!(matches!(
            waiting.heard(http(404)),
            Some(Answer::Show(PhoneStep::Over))
        ));
        assert!(matches!(waiting.heard(http(403)), Some(Answer::Failed(_))));
        assert!(matches!(
            waiting.heard(Ok(DeviceCodeOutcome::Refused)),
            Some(Answer::NotApproved)
        ));
    }
}
