//! The client's sign-in steps in the terms of the sign-in screen.

use feat_connect::{BackendStep, CertPrompt, SignedInfo};
use gpui::SharedString;
use owncord_client::flow::Step;
use owncord_client::types::PendingCert;

/// Where `step` leaves the screen.
pub(super) fn backend_step(step: Step) -> BackendStep {
    match step {
        Step::Connected(done, notes) => BackendStep::Connected(SignedInfo {
            session: done.session,
            server: done.server.into(),
            user_name: done.user_name.map(Into::into),
            user: done.user,
            last_channel: done.last_channel,
            notes,
            drafts: done.drafts,
            waiting: done.waiting,
        }),
        Step::NeedsTotp => BackendStep::NeedsTotp,
        Step::Certificate(p) => BackendStep::Certificate(cert_prompt(&p)),
        Step::SigningOut => BackendStep::SigningOut,
        Step::Busy(wait) => BackendStep::Busy(wait),
        Step::Registrations(r) => BackendStep::Registrations(r),
        Step::PendingApproval => BackendStep::PendingApproval,
        Step::OpenAlready(key) => BackendStep::OpenAlready(key.into()),
        Step::Phone(step) => BackendStep::Phone(step),
        Step::NotConnected(kind) => BackendStep::NotConnected(kind),
    }
}

/// What the screen shows of the certificate `p`.
pub(super) fn cert_prompt(p: &PendingCert) -> CertPrompt {
    CertPrompt {
        host: SharedString::from(p.server_key().as_str().to_owned()),
        fingerprint: SharedString::from(p.fingerprint().to_owned()),
        previous: p.previous().map(|v| SharedString::from(v.to_owned())),
    }
}
