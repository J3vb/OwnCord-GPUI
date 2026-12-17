//! `owncord-native`: the desktop client binary.

use std::process::ExitCode;
use std::sync::Arc;

use owncord_app::logging::{self, LogInitError, LogSettings};
use owncord_app::{RunConfig, metrics};
use owncord_client::PersistRoot;
use owncord_client::platform::{self as os, InstanceError, InstanceOptions, Reply, Startup};

fn main() -> ExitCode {
    metrics::mark_start();
    // First, before the log file is opened: a second launch hands over its
    // request and exits (design note docs/architecture-notes/platform.md
    // section 2). It writes only to stderr.
    let request = os::launch_request();
    let lock = match os::instance::start(InstanceOptions::default(), &request) {
        Ok(Startup::Primary(lock)) => Arc::new(lock),
        Ok(Startup::Forwarded(reply)) => {
            if reply == Reply::Busy {
                eprintln!("owncord-native is running but busy; try again");
            }
            return ExitCode::SUCCESS;
        }
        // The running instance holds the lock but does not answer: this
        // launch must not run beside it (design note section 2).
        Err(e @ InstanceError::NoAnswer) => {
            eprintln!("owncord-native: {e}");
            return ExitCode::SUCCESS;
        }
        Err(e) => {
            eprintln!("owncord-native: {e}");
            return ExitCode::FAILURE;
        }
    };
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
    os::set_process_app_id();
    let config = RunConfig {
        instance: Some((Arc::clone(&lock), request)),
        persist: Some(PersistRoot::Discover),
        ..RunConfig::default()
    };
    let code = match owncord_app::run(config) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            tracing::error!(error = %e, "owncord-native could not start");
            ExitCode::FAILURE
        }
    };
    drop(guard);
    // Held until the log is flushed, so a new primary never shares it.
    drop(lock);
    code
}
