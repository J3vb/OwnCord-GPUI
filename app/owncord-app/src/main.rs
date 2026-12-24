//! `owncord-native`: the desktop client binary.

// No console window beside the app on Windows; the log goes to a file.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use std::path::Path;
use std::process::ExitCode;
use std::sync::Arc;

use owncord_app::RunConfig;
use owncord_app::process::logging::{self, LogInitError, LogSettings};
use owncord_app::process::{failure, metrics, panics, restart};
use owncord_client::PersistRoot;
use owncord_client::last_run::RunWatch;
use owncord_client::logs::{ensure_log_dir, logs_dir};
use owncord_client::platform::{self as os, ErrorFile, InstanceError, Reply, Startup};
use owncord_ui::text::{Key, Text};

fn main() -> ExitCode {
    // Before any other thread starts: it could have become realtime by then.
    os::drop_realtime_priority();
    metrics::mark_start();
    panics::install();
    // First, before the log file is opened: a second launch hands over its
    // request and exits (design note docs/architecture-notes/platform.md
    // section 2), so it says what went wrong itself.
    let request = os::launch_request();
    let lock = match os::instance::start(os::instance_options(), &request) {
        Ok(Startup::Primary(lock)) => Arc::new(lock),
        Ok(Startup::Forwarded(reply)) => {
            if reply == Reply::Busy {
                failure::show(&Text::new(Key::StartBusy).resolve(), None);
            }
            return ExitCode::SUCCESS;
        }
        // The running instance holds the lock but does not answer: this
        // launch must not run beside it (design note section 2).
        Err(InstanceError::NoAnswer) => {
            failure::show(&Text::new(Key::StartBusy).resolve(), None);
            return ExitCode::SUCCESS;
        }
        Err(e) => {
            failure::show(&e.to_string(), None);
            return ExitCode::FAILURE;
        }
    };
    let dir = logs_dir(&PersistRoot::Discover);
    let errors = dir.as_deref().map(library_errors);
    let settings = LogSettings::from_env();
    let (log, bad_directive) = match logging::init(&settings, dir.as_deref()) {
        Ok(log) => (Some(log), None),
        Err(LogInitError::BadDirective(reason)) => (
            logging::init(&LogSettings::default(), dir.as_deref()).ok(),
            Some(reason),
        ),
        Err(LogInitError::AlreadyInitialised(_)) => (None, None),
    };
    let (mut logs, guards) = log.unwrap_or_default();
    let errors = match errors.transpose() {
        Ok(file) => {
            logs.errors = file.flatten();
            None
        }
        Err(e) => Some(e),
    };
    if let Some(reason) = bad_directive {
        tracing::warn!(%reason, "ignoring {}; using the default level", logging::LOG_ENV);
    }
    log_start();
    if let Some(e) = errors {
        tracing::warn!(error = %e, "what other libraries report is not kept");
    }
    if !has_display() {
        // GPUI would run on without a window, holding the instance lock.
        tracing::error!("no display");
        drop(guards);
        failure::show(&Text::new(Key::StartNoDisplay).resolve(), None);
        return ExitCode::FAILURE;
    }
    os::clean_up(&lock);
    os::set_process_app_id();
    let dir = logs.dir.clone().filter(|_| logs.written);
    let run = dir
        .as_deref()
        .map(|dir| RunWatch::start(dir, env!("CARGO_PKG_VERSION")));
    let watch = run.as_ref().map(|(watch, _)| watch.clone());
    if let Some(watch) = &watch {
        panics::watch(watch.clone());
    }
    let config = RunConfig {
        instance: Some((Arc::clone(&lock), request)),
        at_login: os::started_at_login(std::env::args_os().skip(1)),
        persist: Some(PersistRoot::Discover),
        logs,
        run,
        ..RunConfig::default()
    };
    let result = owncord_app::run(config);
    if let Some(watch) = &watch {
        watch.ended();
    }
    if let Err(e) = &result {
        tracing::error!(error = %e, "owncord-native could not start");
    } else {
        tracing::info!("owncord-native ended");
    }
    // Written out before the message: the user may open the file from it.
    drop(guards);
    // Held until the log is flushed, so a new primary never shares it.
    drop(lock);
    match result {
        Ok(()) => match restart::start_if_wanted() {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                failure::show(&e.to_string(), None);
                ExitCode::FAILURE
            }
        },
        Err(e) => {
            failure::show(&e.to_string(), dir.as_deref());
            ExitCode::FAILURE
        }
    }
}

/// The first line of a run: which app on which system.
fn log_start() {
    let system = os::System::read();
    tracing::info!(
        version = env!("CARGO_PKG_VERSION"),
        os = std::env::consts::OS,
        system = system.version.as_str(),
        desktop = system.desktop,
        window_system = system.window_system,
        limits = os::realtime_limits(),
        "owncord-native starting"
    );
}

/// Whether there is a desktop to open a window on.
fn has_display() -> bool {
    let names = |v| std::env::var_os(v).is_some_and(|s| !s.is_empty());
    !cfg!(target_os = "linux") || names("DISPLAY") || names("WAYLAND_DISPLAY")
}

/// Keeps what libraries write to the error output beside the log.
fn library_errors(dir: &Path) -> Result<Option<ErrorFile>, Box<dyn std::error::Error>> {
    ensure_log_dir(dir)?;
    let file = logging::library_errors(dir);
    Ok(file.start()?.then_some(file))
}
