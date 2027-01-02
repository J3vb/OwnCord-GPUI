//! The certificate of a server nobody signed in to yet.

use std::sync::{Arc, PoisonError};

use feat_connect::{BackendStep, CertPrompt, StepTask};
use gpui::{App, Task};
use owncord_bridge::{ask, spawn_tokio};
use owncord_client::types::FailureKind;

use crate::actions::connect::ClientConnect;
use crate::actions::connect::steps::cert_prompt;

impl ClientConnect {
    /// Asks the server at `address` for its certificate, and keeps it for
    /// [`Self::trust_shown`].
    pub(super) fn offer_certificate(
        &self,
        address: &str,
        cx: &mut App,
    ) -> Task<Option<CertPrompt>> {
        if self.blocked() {
            return Task::ready(None);
        }
        let task = spawn_tokio(cx, self.sign_ins.certificate_of(address.to_owned()));
        let offered = Arc::clone(&self.offered);
        cx.spawn(async move |_| {
            let pending = task.await.ok().flatten()?;
            let prompt = cert_prompt(&pending);
            *offered.lock().unwrap_or_else(PoisonError::into_inner) = Some(pending);
            Some(prompt)
        })
    }

    /// Trusts the kept certificate when it is the one on screen.
    pub(super) fn trust_shown(&self, shown: &CertPrompt, cx: &mut App) -> StepTask {
        // Only the certificate the user saw is pinned.
        let mut offered = self.offered.lock().unwrap_or_else(PoisonError::into_inner);
        let pending = offered.take();
        drop(offered);
        let Some(pending) = pending.filter(|p| cert_prompt(p) == *shown) else {
            return Task::ready(Err(FailureKind::Certificate.into()));
        };
        let trust = self.sign_ins.trust(pending);
        ask(cx, FailureKind::Certificate.into(), async move {
            trust.await.map(|()| BackendStep::Trusted)
        })
    }
}
