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

pub mod alerts;
pub mod app;
pub mod appearance;
pub mod call;
pub mod call_alerts;
pub mod call_keys;
mod certificates;
pub mod chat;
pub mod connect_backend;
pub mod drawing;
pub mod failure;
pub mod forums;
pub mod graphics;
pub mod health;
pub mod idle;
pub mod logging;
pub mod metrics;
pub mod moderation;
pub mod notifications;
pub mod panics;
mod people;
pub mod platform;
pub mod restart;
mod save_notice;
pub mod self_voice;
mod server_choices;
mod server_faces;
pub mod settings;
pub mod shell;
pub mod sounds;
pub mod streamer;
pub mod text_images;
pub mod theme_keep;
pub mod time_format;
pub mod tray;
pub mod updates;
pub mod voice;
pub mod voice_keys;
pub mod voice_notices;
pub mod window_place;
#[cfg(windows)]
mod youtube;
pub mod zoom;

pub use app::{RunConfig, StartError, Started, run};
