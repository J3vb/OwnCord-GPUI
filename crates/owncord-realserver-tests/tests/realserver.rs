//! Real-server scenarios (section 12, integration row): `owncord-client`
//! against the OwnCord server built at the pinned commit, over real TLS
//! sockets and real time. Each test starts its own server.
//!
//! Every test is `#[ignore]`d so `cargo test --workspace` stays hermetic;
//! run them with `scripts/realserver.sh test` (or set `OWNCORD_SERVER_BIN`
//! and pass `--ignored`). Voice is signalling only: the server runs without
//! LiveKit and the client's engine is `FakeVoiceEngine`.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]
#![allow(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]

#[path = "scenarios/account.rs"]
mod account;
#[path = "scenarios/actions.rs"]
mod actions;
#[path = "scenarios/channels.rs"]
mod channels;
#[path = "scenarios/connection.rs"]
mod connection;
#[path = "scenarios/device_codes.rs"]
mod device_codes;
#[path = "scenarios/dm_calls.rs"]
mod dm_calls;
#[path = "scenarios/forums.rs"]
mod forums;
#[path = "scenarios/forward.rs"]
mod forward;
#[path = "scenarios/frames.rs"]
mod frames;
#[path = "scenarios/guard.rs"]
mod guard;
mod harness;
#[path = "scenarios/invites.rs"]
mod invites;
#[path = "scenarios/long_run.rs"]
mod long_run;
#[path = "scenarios/media.rs"]
mod media;
#[path = "scenarios/member_actions.rs"]
mod member_actions;
#[path = "scenarios/moderation.rs"]
mod moderation;
#[path = "scenarios/polls.rs"]
mod polls;
#[path = "scenarios/presence.rs"]
mod presence;
#[path = "scenarios/shapes.rs"]
mod shapes;
#[path = "scenarios/sign_in.rs"]
mod sign_in;
#[path = "scenarios/voice_messages.rs"]
mod voice_messages;
