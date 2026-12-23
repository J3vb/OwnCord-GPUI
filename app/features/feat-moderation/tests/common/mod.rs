//! The app around the screens, without a server.

#![allow(
    dead_code,
    unreachable_pub,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "each test file uses its own part; G-071: helpers are not #[test] fns"
)]

pub mod members;
pub mod standing;
