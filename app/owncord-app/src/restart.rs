//! Starting the app again (Clear all cache & restart, D-186). The new
//! process starts once this one has let go of the instance lock and its log,
//! so it is an ordinary first launch.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use gpui::{App, Task};
use owncord_client::settings::{SettingsStore, registry};

/// The settings a reset keeps: those of the current client (without the input
/// mode and its key, somebody who uses push to talk would be heard all the
/// time in the next call), and what the user answered about looking for
/// updates.
const KEPT_SETTINGS: &[&str] = &[
    registry::THEME,
    registry::NOTIFICATION_LEVEL,
    registry::INPUT_MODE,
    registry::PUSH_TO_TALK_KEY,
    registry::PUSH_TO_TALK_RELEASE_MS,
    registry::UPDATE_CHECKS,
    registry::UPDATE_NOTICE,
];

static WANTED: AtomicBool = AtomicBool::new(false);

/// Runs `clear`, puts most settings back to their defaults and starts the app
/// again. Returns `false`, with no setting changed and the app going on, when
/// `clear` does, or when a recovery secret waits to be saved: then nothing is
/// cleared either. A second call goes through, as a second quit does.
pub fn clear_and_restart(
    store: Arc<SettingsStore>,
    clear: impl FnOnce(&mut App) -> Task<bool>,
    cx: &mut App,
) -> Task<bool> {
    if crate::platform::held_for_secret(cx) {
        return Task::ready(false);
    }
    let clear = clear(cx);
    let (done, result) = tokio::sync::oneshot::channel();
    // Detached: closing the window that asked must not cut it halfway.
    cx.spawn(async move |cx| {
        let cleared = clear.await;
        if cleared {
            store.reset_all_but(KEPT_SETTINGS);
            // Set first: a secret that came meanwhile holds this quit, and
            // the app then starts again after the next one.
            after_quit();
            cx.update(crate::platform::quit);
        }
        let _ = done.send(cleared);
    })
    .detach();
    cx.background_executor()
        .spawn(async move { result.await.unwrap_or(false) })
}

/// Starts the app again once it has quit.
pub fn after_quit() {
    WANTED.store(true, Ordering::Release);
}

/// Whether the app starts again when it ends.
#[must_use]
pub fn wanted() -> bool {
    WANTED.load(Ordering::Acquire)
}

/// Starts the app again if that was asked for. Call it last in `main`.
///
/// # Errors
///
/// When the new process did not start.
pub fn start_if_wanted() -> std::io::Result<()> {
    if WANTED.swap(false, Ordering::AcqRel) {
        owncord_client::platform::start_again()?;
    }
    Ok(())
}
