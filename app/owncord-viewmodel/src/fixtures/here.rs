//! Which server a test has on screen.
//!
//! Ids start at 1 on every server, so an action sent to the wrong one meets a
//! channel or a message there. A fake that stands for the app therefore asks
//! [`here`] about every session it is given (D-558).

use std::cell::Cell;

use owncord_client::types::SessionId;

thread_local! {
    static SHOWN: Cell<Option<SessionId>> = const { Cell::new(None) };
}

/// From now on this test acts on `session`. [`load`](super::load) says so of
/// the server it opens; a test that goes to another one says it itself.
pub fn shows(session: SessionId) {
    SHOWN.set(Some(session));
}

/// Fails unless `session` is the server the test acts on.
#[track_caller]
pub fn here(session: SessionId) {
    assert_eq!(Some(session), SHOWN.get(), "for another server");
}
