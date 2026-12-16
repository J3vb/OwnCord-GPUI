//! `owncord-desktop` (L2).
//!
//! Owns: Safe logic over the platform adapters: activity detection rules, push-
//! to-talk state machine, tray menu model, unread badge model, autostart entry
//! content, window preferences, notification text building and escaping, crash
//! log formatting, external-open URL policy.
//!
//! Never: No `unsafe`, no OS API crates, no network.
//!
//! Layer rules: `docs/architecture.md` section 2.3 and 2.4.

// Layer edges from docs/architecture.md section 2.4, declared ahead of use
// so the layering compiles from day one; step 1 replaces these with real
// imports. `cargo xtask check-deps` keeps the edges inside the table.
use owncord_platform as _;
use owncord_proto as _;
use owncord_text as _;
