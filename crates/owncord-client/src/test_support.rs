//! Test-only helpers (feature `test-support`), never used by production
//! code. They live here rather than in `owncord-testserver` so the dev
//! crates stay below `owncord-client` and a test sees one copy of its types.
//!
//! - [`SlowAccount`]: an account over a keychain that answers slowly.
//! - [`FakeSignIn`]: sign-in results from an endpoint that accepts anything.
//! - [`EarlierRun`]: what an earlier run left behind, for the next start.
//! - [`steps_without_store`]: the sign-in steps on a PC without a password
//!   store.
//! - [`FakePictures`]: moving pictures in place of the voice engine's.
//! - [`saved_profiles`]: a server list that counts as saved.
//! - [`local_transport`] and [`local_sign_in`]: requests to a plain HTTP
//!   server the test runs on this computer.

mod account;
mod local;
mod no_store;
#[cfg(test)]
mod scratch;
mod signin;

pub use crate::flow::earlier_run::EarlierRun;
pub use account::SlowAccount;
pub use local::{local_sign_in, local_transport};
pub use no_store::{sign_ins_without_store, signed_in_as, steps_without_store};
pub use owncord_proto::payloads::DeviceCodeClaimed;
pub use owncord_voice_api::{
    FakePictures, FakeVoiceEngine, VoiceDirective, VoiceOutput, VoiceOutputKind, output_channel,
    test_security, video_channel,
};
#[cfg(test)]
pub(crate) use scratch::Scratch;
pub use signin::{FAKE_TOKEN, FAKE_USER, FakeSignIn, SUSPENDED_TOKEN};

/// An empty server list whose changes count as saved, though nothing is
/// written.
pub fn saved_profiles() -> crate::ProfileStore {
    struct Nowhere;
    impl crate::profiles::ProfileSink for Nowhere {
        fn profiles_changed(&self, _: owncord_persist::ProfileFile) {}
    }
    crate::ProfileStore::new(Some(std::sync::Arc::new(Nowhere)))
}

/// The failure of a step whose server could not be reached.
pub fn unreachable_server() -> crate::FlowError {
    crate::FlowError::from(owncord_transport::TransportError::Connect)
}

/// The failure of a password step the server refused (HTTP 401).
pub fn refused_password() -> crate::FlowError {
    crate::FlowError::from(owncord_transport::TransportError::Http {
        status: 401,
        api_code: Some(owncord_proto::RestErrorCode::Unauthorized),
    })
}

/// The failure of a step a web page answered instead of the server.
pub fn web_page() -> crate::FlowError {
    crate::FlowError::Transport(owncord_transport::TransportError::WebPage { status: 200 })
}

/// The failure of a password step a busy server put off (HTTP 429,
/// `AUTH_BUSY`), asking to wait `seconds`.
pub fn busy_server(seconds: u64) -> crate::FlowError {
    crate::FlowError::from(crate::SignInError {
        error: owncord_transport::TransportError::Http {
            status: 429,
            api_code: Some(owncord_proto::RestErrorCode::AuthBusy),
        },
        refusal: Box::new(owncord_transport::Refusal {
            retry_after: Some(std::time::Duration::from_secs(seconds)),
            ..Default::default()
        }),
    })
}
