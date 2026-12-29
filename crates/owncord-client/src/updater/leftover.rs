//! The file of an earlier download: an installer that has done its work, or
//! what a download left that was cut off with the app.

use std::io::ErrorKind;

use owncord_platform::install::InstallKind;

use super::Updater;

impl Updater {
    /// Removes it, unless a download or a checked update still needs it. An
    /// installer that still runs is locked, and goes at the next check.
    pub(super) async fn remove_leftover(&self) {
        let Ok(_one) = self.fetching.try_lock() else {
            return;
        };
        if self.target().is_none() {
            return;
        }
        match tokio::fs::remove_file(self.staged()).await {
            Err(e) if e.kind() != ErrorKind::NotFound => {
                tracing::info!(error = %e, "an old update file is still there");
                return;
            }
            _ => {}
        }
        if !matches!(self.setup.install, InstallKind::AppImage(_)) {
            // Only when nothing else is in it.
            drop(tokio::fs::remove_dir(&self.setup.folder).await);
        }
    }
}
