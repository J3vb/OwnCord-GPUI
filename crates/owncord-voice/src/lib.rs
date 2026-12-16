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

// Layer edges from docs/architecture.md section 2.4, declared ahead of use
// so the layering compiles from day one; step 1 replaces these with real
// imports. `cargo xtask check-deps` keeps the edges inside the table.
use owncord_crypto as _;
use owncord_platform as _;
use owncord_proto as _;
use owncord_transport as _;
use owncord_voice_api as _;

mod unavailable;

pub use unavailable::UnavailableEngine;
