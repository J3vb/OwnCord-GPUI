//! The file of an earlier download: an installer that has done its work, or
//! what a download left that was cut off with the app.

use std::io::ErrorKind;
use std::sync::Arc;

use owncord_platform::install::InstallKind;

use super::{Updater, blocking};

impl Updater {
    /// Removes it, unless a download or a checked update still needs it. An
    /// installer that still runs is locked, and goes at the next check.
    pub(super) async fn remove_leftover(&self) {
        let Ok(one) = Arc::clone(&self.fetching).try_lock_owned() else {
            return;
        };
        if self.target().is_none() {
            return;
        }
        let file = self.staged();
        let folder = match self.setup.install {
            InstallKind::AppImage(_) => None,
            _ => Some(self.setup.folder.clone()),
        };
        let remove = move || {
            // Kept until the files are gone, also when the check is dropped:
            // the next download writes to the same place.
            let _one = one;
            match std::fs::remove_file(file) {
                Err(e) if e.kind() != ErrorKind::NotFound => {
                    tracing::info!(error = %e, "an old update file is still there");
                }
                // Only when nothing else is in it.
                _ => drop(folder.map(std::fs::remove_dir)),
            }
            Ok(())
        };
        // Nothing of the check depends on it.
        let _ = blocking(remove).await;
    }
}
