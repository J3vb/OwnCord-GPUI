//! `owncord-interop-tests` (dev).
//!
//! Owns: the voice interop test (`docs/architecture/12-testing.md` section 12, voice
//! row; D-58). The real stack, `owncord-client` with its voice orchestrator
//! and `owncord_voice::LiveKitEngine`, runs as the `interop-peer` program
//! with a synthetic audio device: it publishes a known tone through the
//! capture path and records what the engine decodes into the playout path.
//! `harness/interop.spec.ts` runs it next to the current client (Playwright,
//! OwnCord's own end-to-end fixtures) on a real OwnCord server and a real
//! LiveKit SFU, and `harness/run.sh` sets that up.
//!
//! Never: a dependency of any crate. This library holds what the program
//! and its unit tests share; nothing here dials a socket (the program's
//! sockets come from `owncord-transport`).
//!
//! Layer rules: `docs/architecture/02-crates.md` section 2.3 and 2.4.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: the whole crate is test support"
)]
#![allow(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]

pub mod audio;
pub mod observe;
pub mod pictures;
pub mod screens;
pub mod servers;
pub mod sounds;
pub mod tone;
