//! `owncord-voice-api` (L1).
//!
//! Owns: The `VoiceEngine` trait and its value types: `VoiceDirective`,
//! `VoiceInbound`, `VoiceOutput`, `VoiceOwner`, `CallOwnership`, device and
//! stats types; a `FakeVoiceEngine` behind a `test-support` feature.
//!
//! Never: No implementation of the engine.
//!
//! Layer rules: `docs/architecture.md` section 2.3 and 2.4.

// Layer edges from docs/architecture.md section 2.4, declared ahead of use
// so the layering compiles from day one; step 1 replaces these with real
// imports. `cargo xtask check-deps` keeps the edges inside the table.
use owncord_proto as _;
