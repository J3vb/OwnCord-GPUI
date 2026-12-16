//! `owncord-app` (L6).
//!
//! Owns: `main`, process setup (hardening, crash hooks, TLS provider install,
//! tracing, runtime), the window, shell layout, destination table,
//! tray/hotkey/deep-link wiring, notifications through GPUI; constructs the
//! real `owncord-voice` engine and hands it to the client.
//!
//! Never: Feature logic.
//!
//! Layer rules: `docs/architecture.md` section 2.3 and 2.4.

pub mod logging;

// Layer edges from docs/architecture.md section 2.4, declared ahead of use
// so the layering compiles from day one; later steps replace these with real
// imports. `cargo xtask check-deps` keeps the edges inside the table.
use owncord_bridge as _;
use owncord_client as _;
use owncord_ui as _;
use owncord_viewmodel as _;
use owncord_voice as _;
