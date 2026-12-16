//! `owncord-client` (L3).
//!
//! Owns: The `Client` facade: session registry keyed by `SessionId`, profile
//! store, sign-in flows, secrets (through platform), the authoritative
//! `SettingsStore`, consent and streamer-mode gates, voice orchestration and
//! call ownership, `ImageStore`, notification policy, update checker; exposes
//! `ClientHandle` commands and `ClientEvents`.
//!
//! Never: No GPUI and no LiveKit: it only knows `dyn VoiceEngine`.
//!
//! Layer rules: `docs/architecture.md` section 2.3 and 2.4.

// Layer edges from docs/architecture.md section 2.4, declared ahead of use
// so the layering compiles from day one; step 1 replaces these with real
// imports. `cargo xtask check-deps` keeps the edges inside the table.
use owncord_core as _;
use owncord_crypto as _;
use owncord_desktop as _;
use owncord_persist as _;
use owncord_platform as _;
use owncord_proto as _;
use owncord_text as _;
use owncord_transport as _;
use owncord_voice_api as _;
