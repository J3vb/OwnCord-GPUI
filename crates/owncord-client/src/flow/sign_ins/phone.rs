//! A sign-in by a phone that scans this PC's code, as steps of an attempt.

use std::future::Future;

use owncord_transport::TransportError;

use super::{Keep, Resume, SignIns, Step, StepResult, failure};
use crate::device_codes::sign_in::{Answer, PhoneStep, Waiting};
use crate::flow::FlowError;
use crate::types::FailureKind;

impl SignIns {
    /// Asks the server at `address` for a code a signed-in phone can scan;
    /// leads to [`PhoneStep::Code`]. Go on with [`Self::wait_for_phone`].
    pub fn phone_code(&self, address: String) -> impl Future<Output = StepResult> + Send + 'static {
        let this = self.starting();
        self.run(async move {
            let target = this.flow().await.target(&address);
            let target = target.map_err(|e| failure(&e))?;
            let key = target.key().as_str().to_owned();
            if !this.take_over(&key).await {
                return Ok(Step::OpenAlready(key));
            }
            this.with(|s| s.target = Some(target));
            this.resume(Resume::Phone).await
        })
    }

    pub(super) async fn phone_step(self) -> StepResult {
        let target = self.stepping(Resume::Phone)?;
        match self.flow().await.open_device_code(&target).await {
            Ok(opened) => {
                let (waiting, code) = Waiting::start(opened, target.transport.addr());
                self.with(|s| {
                    s.resume = None;
                    s.phone = Some(waiting);
                });
                Ok(Step::Phone(code))
            }
            Err(FlowError::Transport(TransportError::Http { status: 404, .. }))
            | Err(FlowError::Refused {
                error: TransportError::Http { status: 404, .. },
                ..
            }) => self.over(FailureKind::NoPhoneSignIn),
            Err(e) => self.stopped(&e),
        }
    }

    /// Waits for what the phone does with the code of [`Self::phone_code`]:
    /// [`PhoneStep::Number`] once it scanned it (call this again), then a
    /// session.
    pub fn wait_for_phone(&self) -> impl Future<Output = StepResult> + Send + 'static {
        let this = self.current();
        self.run(async move { this.watch_phone().await })
    }

    async fn watch_phone(self) -> StepResult {
        let pending = self.with(|s| s.target.clone().zip(s.phone.clone()));
        let Some((target, mut waiting)) = pending else {
            return Err(FailureKind::Session.into());
        };
        let flow = self.flow().await;
        loop {
            let secret = waiting.turn().await;
            // Nobody waits any more: a session that is not collected is not
            // made either.
            if self.attempt.is_cancelled() {
                return Err(FailureKind::Session.into());
            }
            let Some(secret) = secret else {
                self.with(std::mem::take);
                return Ok(Step::Phone(PhoneStep::Over));
            };
            let answer = flow.poll_device_code(&target, secret).await;
            match waiting.heard(answer) {
                None => {}
                Some(Answer::Show(step)) => {
                    let goes_on = step != PhoneStep::Over;
                    self.with(|s| s.phone = goes_on.then_some(waiting));
                    return Ok(Step::Phone(step));
                }
                Some(Answer::SignedIn(username, signed)) => {
                    let user = signed.user.as_ref().map(|u| u.id);
                    // Nothing was said about remembering: what is saved for
                    // this account stays, another's sign-in here goes.
                    let key = target.key().as_str();
                    let same = (self.profiles.list().iter())
                        .any(|s| s.key == key && s.remembered.is_some() && s.remembered == user);
                    self.with(|s| {
                        s.phone = None;
                        s.who = Some((target.address().to_owned(), username));
                        s.keep = if same { Keep::AsItWas } else { Keep::Nothing };
                    });
                    return self.connect(signed).await;
                }
                Some(Answer::NotApproved) => return self.over(FailureKind::NotApproved),
                Some(Answer::Failed(e)) => {
                    self.with(std::mem::take);
                    return Err(failure(&e));
                }
            }
        }
    }

    /// Ends the attempt for `why`.
    fn over(&self, why: FailureKind) -> StepResult {
        self.with(std::mem::take);
        Err(why.into())
    }
}
