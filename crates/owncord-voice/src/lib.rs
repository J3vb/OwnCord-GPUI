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
//! Layer rules: `docs/architecture/02-crates.md` section 2.3 and 2.4.

#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

pub mod app_sound;
pub mod audio;
pub mod camera;
mod e2ee;
mod engine;
mod outlets;
mod room;
pub mod screen;
mod unavailable;
mod video;

pub use engine::{Devices, LiveKitEngine, SessionServers};
pub use unavailable::UnavailableEngine;
