//! A sign-in with the code a signed-in PC shows, as steps of an attempt.
//!
//! Such a code names the certificate that PC trusts for the server. The first
//! connection is compared with it: another certificate ends the sign-in, and
//! the same one is still asked about, as on any first connection. After
//! another certificate the one of the code is kept, so the next sign-in at
//! that server does not offer the other one either, until a new code is
//! scanned or the app closes.

use std::future::Future;
use std::sync::PoisonError;

use owncord_transport::{PendingCert, TransportError};

use super::{Resume, SignIns, Step, StepResult, failure};
use crate::device_codes::cert_in_code;
use crate::device_codes::scan::ScannedCode;
use crate::device_codes::sign_in::{PhoneStep, Waiting};
use crate::flow::FlowError;
use crate::types::FailureKind;

impl SignIns {
    /// Takes the code a signed-in PC shows; leads to [`PhoneStep::Confirm`],
    /// or to [`PhoneStep::Over`] for a code that is over or used. Go on with
    /// [`Self::wait_for_phone`] once the user said it is their account.
    pub fn scanned_code(
        &self,
        code: ScannedCode,
    ) -> impl Future<Output = StepResult> + Send + 'static {
        let this = self.starting();
        self.run(async move {
            let target = this.flow().await.target(&code.host);
            let target = target.map_err(|e| failure(&e))?;
            let key = target.key().as_str().to_owned();
            if !this.take_over(&key).await {
                return Ok(Step::OpenAlready(key));
            }
            this.other_certs().remove(&key);
            this.with(|s| s.target = Some(target));
            this.resume(Resume::Scanned(code)).await
        })
    }

    pub(super) async fn scanned_step(self, code: ScannedCode) -> StepResult {
        let target = self.stepping(Resume::Scanned(code.clone()))?;
        let flow = self.flow().await;
        if let Some(cert) = &code.cert {
            // The code goes out only after the server showed its
            // certificate, which a renewed one may have changed just now.
            if let Err(e) = flow.server_info(&target).await {
                return self.stopped(&e);
            }
            // Nobody waits any more: the code stays unused.
            if self.attempt.is_cancelled() {
                return Err(FailureKind::Session.into());
            }
            if let Some(trusted) = target.transport.trusted_cert()
                && cert_in_code(&trusted).as_ref() != Some(cert)
            {
                return self.other_certificate(target.key().as_str(), cert);
            }
        }
        match flow.claim_device_code(&target, code.code).await {
            Ok(claimed) => {
                let (waiting, question) = Waiting::claimed(claimed, target.transport.addr());
                self.with(|s| {
                    s.resume = None;
                    s.phone = Some(waiting);
                });
                Ok(Step::Phone(question))
            }
            Err(e) if is_gone(&e) => {
                self.with(std::mem::take);
                Ok(Step::Phone(PhoneStep::Over))
            }
            Err(e) => self.stopped(&e),
        }
    }

    /// The question about a certificate the server showed, unless a scanned
    /// code named another one.
    pub(super) fn cert_question(&self, pending: &PendingCert) -> StepResult {
        let key = pending.server_key().as_str();
        let named = self.with(|s| match &s.resume {
            Some(Resume::Scanned(code)) => code.cert.clone(),
            _ => None,
        });
        let named = named.or_else(|| self.other_certs().get(key).cloned());
        if let Some(named) = named
            && cert_in_code(pending.fingerprint()).as_ref() != Some(&named)
        {
            return self.other_certificate(key, &named);
        }
        self.with(|s| s.cert = Some(pending.clone()));
        Ok(Step::Certificate(pending.clone()))
    }

    fn other_certificate(&self, key: &str, named: &str) -> StepResult {
        tracing::warn!("the server's certificate is not the one in the scanned code");
        // A newer code may have replaced the one of a cancelled sign-in.
        if !self.attempt.is_cancelled() {
            self.other_certs().insert(key.to_owned(), named.to_owned());
        }
        self.over(FailureKind::OtherCertificate)
    }

    fn other_certs(&self) -> std::sync::MutexGuard<'_, std::collections::HashMap<String, String>> {
        (self.other_certs.lock()).unwrap_or_else(PoisonError::into_inner)
    }
}

/// Whether the server does not know the code (any more).
pub(super) fn is_gone(e: &FlowError) -> bool {
    matches!(
        e,
        FlowError::Transport(TransportError::Http { status: 404, .. })
            | FlowError::Refused {
                error: TransportError::Http { status: 404, .. },
                ..
            }
    )
}
