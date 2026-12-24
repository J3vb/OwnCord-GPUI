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

pub mod actions;
pub mod alerts;
pub mod app;
pub mod desktop;
pub mod follow;
pub mod platform;
pub mod process;
pub mod voice;
pub mod window;

pub use app::{RunConfig, StartError, Started, run};
