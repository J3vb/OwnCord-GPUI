//! `owncord-voice` (L2).
//!
//! Owns: The `VoiceEngine` implementation: a LiveKit `Room` per join attempt,
//! the E2EE key-holder state machine and key provider glue, audio capture and
//! playout, camera and screen capture, app-audio share, remote video into
//! latest-frame mailboxes, stats. Only `owncord-app` depends on it, so
//! libwebrtc is linked nowhere else.
//!
//! Never: No server WebSocket, no UI.
//!
//! Layer rules: `docs/architecture.md` section 2.3 and 2.4.

// Layer edge from docs/architecture.md section 2.4, declared ahead of use.
// `cargo xtask check-deps` keeps the edges inside the table.
use owncord_platform as _;

pub mod audio;
pub mod e2ee;
mod engine;
mod room;
mod unavailable;
mod video;

pub use engine::{LiveKitEngine, SessionServers};
pub use unavailable::UnavailableEngine;
