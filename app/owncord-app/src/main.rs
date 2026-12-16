//! `owncord-native`: the desktop client binary.

use std::process::ExitCode;

use owncord_app::logging::{self, LogInitError, LogSettings};
use owncord_app::{RunConfig, metrics};

fn main() -> ExitCode {
    metrics::mark_start();
    let settings = LogSettings::from_env();
    let (guard, bad_directive) = match logging::init(&settings) {
        Ok(guard) => (Some(guard), None),
        Err(LogInitError::BadDirective(reason)) => {
            (logging::init(&LogSettings::default()).ok(), Some(reason))
        }
        Err(LogInitError::AlreadyInitialised(_)) => (None, None),
    };
    if let Some(reason) = bad_directive {
        tracing::warn!(%reason, "ignoring {}; using the default level", logging::LOG_ENV);
    }
    tracing::info!(
        version = env!("CARGO_PKG_VERSION"),
        "owncord-native starting"
    );
    let code = match owncord_app::run(RunConfig::default()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            tracing::error!(error = %e, "owncord-native could not start");
            ExitCode::FAILURE
        }
    };
    drop(guard);
    code
}
