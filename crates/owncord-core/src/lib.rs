//! `owncord-core` (L2).
//!
//! Owns: Per-server `ServerSession`: connection state machine (auth, resume,
//! replay, gap detection, liveness, backoff), typed REST API, domain state and
//! reducers producing `Delta`s, subscriptions and staleness, focus and read
//! derivation from `VisiblePanes`, the outbox, history windows, permissions,
//! capabilities, server clock.
//!
//! Never: No GPUI, no LiveKit, no audio devices, no OS calls.
//!
//! Layer rules: `docs/architecture.md` section 2.3 and 2.4.

// Layer edges from docs/architecture.md section 2.4, declared ahead of use
// so the layering compiles from day one; step 1 replaces these with real
// imports. `cargo xtask check-deps` keeps the edges inside the table.
use owncord_crypto as _;
use owncord_persist as _;
use owncord_proto as _;
use owncord_text as _;
use owncord_transport as _;
