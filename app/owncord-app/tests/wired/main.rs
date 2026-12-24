//! Every action the app gives its screens, over a running client: what the
//! server, or the voice engine, got for each call. The screens' own tests use
//! fakes of these actions.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]
#![allow(unreachable_pub, reason = "the modules of one test program")]

mod guard;
mod messages;
mod moderation;
mod people;
mod rest;
mod rig;
mod servers;
mod settings;
mod voice;
