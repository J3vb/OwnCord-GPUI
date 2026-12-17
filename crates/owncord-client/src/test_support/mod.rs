//! Test-only helpers (feature `test-support`), never used by production
//! code. They live here rather than in `owncord-testserver` so the dev
//! crates stay below `owncord-client` and a test sees one copy of its types.
//!
//! - [`SlowAccount`]: an account over a keychain that answers slowly.
//! - [`FakeSignIn`]: sign-in results from an endpoint that accepts anything.

mod account;
mod signin;

pub use account::SlowAccount;
pub use signin::{FAKE_TOKEN, FakeSignIn};

/// The failure of a password step the server refused (HTTP 401).
pub fn refused_password() -> crate::FlowError {
    crate::FlowError::from(owncord_transport::TransportError::Http {
        status: 401,
        api_code: None,
    })
}
