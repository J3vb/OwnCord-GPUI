//! The moderation screens over a server that is not there: what a user sees
//! and presses, and what the server is asked.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

mod banned;
mod center;
mod common;
mod member;
mod member_menu;
mod notices;
mod offers;
mod purge;
mod queue;
mod report_dialog;
