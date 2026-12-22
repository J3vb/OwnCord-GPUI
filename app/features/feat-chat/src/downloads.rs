//! Downloads the user asked for (UI-19): the save dialog, then the file
//! streams to the chosen path on the tokio runtime while its card shows the
//! progress. One download per file at a time: a second click while one runs
//! does nothing. A video opens in the system's player (O-05, D-157): it
//! downloads into the account's cache first, or opens at once when it is
//! already there.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use gpui::{App, AppContext as _, Entity, Global};
use owncord_bridge::Tokio;
use owncord_client::downloads::{
    FileSaver, SaveError, clean_file_name, downloads_dir, fetch_for_opening, open_path,
};
use owncord_client::images::BoxFuture;
use owncord_client::types::{Attachment, SessionId};

/// How often a card redraws its progress while a download runs.
const PROGRESS_EVERY: Duration = Duration::from_millis(250);

/// A file's download, as its card shows it.
#[derive(Debug, Clone)]
pub enum Download {
    /// Running: bytes written so far and the file's size.
    Running {
        /// Bytes on disk so far.
        done: Arc<AtomicU64>,
        /// The size the server gave.
        size: u64,
    },
    /// The last try failed.
    Failed,
}

impl Download {
    /// Percent done, 0 to 100, while running.
    pub fn percent(&self) -> Option<u8> {
        match self {
            Self::Running { done, size } => {
                let done = done.load(Ordering::Relaxed);
                let pct = done.saturating_mul(100).checked_div(*size).unwrap_or(0);
                Some(u8::try_from(pct.min(100)).unwrap_or(100))
            }
            Self::Failed => None,
        }
    }
}

type JobKey = (SessionId, Arc<str>);

/// The downloads that run or failed, by session and attachment id.
#[derive(Default)]
pub struct DownloadJobs {
    jobs: HashMap<JobKey, Download>,
}

impl DownloadJobs {
    /// The download of attachment `id` of `session`, if one runs or failed.
    pub fn get(&self, session: SessionId, id: &str) -> Option<&Download> {
        self.jobs.get(&(session, Arc::from(id)))
    }
}

/// The app's downloads.
#[derive(Clone)]
pub struct Downloads {
    saver: Arc<dyn FileSaver>,
    jobs: Entity<DownloadJobs>,
}

impl Global for Downloads {}

/// Starts downloads; without a tokio runtime the buttons do nothing.
pub fn init_downloads(saver: Arc<dyn FileSaver>, cx: &mut App) {
    let jobs = cx.new(|_| DownloadJobs::default());
    cx.set_global(Downloads { saver, jobs });
}

impl Downloads {
    /// The jobs to observe, if downloads run.
    pub fn jobs(cx: &App) -> Option<Entity<DownloadJobs>> {
        cx.try_global::<Self>().map(|d| d.jobs.clone())
    }

    /// The download of attachment `id` of `session`.
    pub fn state(session: SessionId, id: &str, cx: &App) -> Option<Download> {
        let d = cx.try_global::<Self>()?;
        d.jobs.read(cx).get(session, id).cloned()
    }

    /// Asks where to save `attachment`, then downloads it there. Nothing
    /// happens while the same file is downloading.
    pub fn save(session: SessionId, attachment: &Attachment, cx: &mut App) {
        if Self::running(session, &attachment.id, cx) {
            return;
        }
        let name = clean_file_name(&attachment.filename);
        let chosen = cx.prompt_for_new_path(&downloads_dir(), Some(&name));
        let (id, size) = (attachment.id.clone(), attachment.size);
        cx.spawn(async move |cx| {
            if let Ok(Ok(Some(dest))) = chosen.await {
                cx.update(|cx| {
                    Self::save_to(session, &id, size, dest, cx);
                });
            }
        })
        .detach();
    }

    fn running(session: SessionId, id: &str, cx: &App) -> bool {
        matches!(Self::state(session, id, cx), Some(Download::Running { .. }))
    }

    /// Downloads attachment `id` of `session` (`size` bytes) to `dest`.
    /// Returns false when that file is already downloading or downloads do
    /// not run.
    pub fn save_to(session: SessionId, id: &str, size: u64, dest: PathBuf, cx: &mut App) -> bool {
        let Some(d) = cx.try_global::<Self>().cloned() else {
            return false;
        };
        if Self::running(session, id, cx) {
            return false;
        }
        let done = Arc::new(AtomicU64::new(0));
        let job = d
            .saver
            .save(session, id.to_owned(), dest, Arc::clone(&done));
        Self::run(&d, session, id, size, done, job, None, cx)
    }

    /// Opens video `attachment` in the system's player: from the account's
    /// cache when it is there whole, else after downloading it there. The
    /// copy always carries a video extension.
    /// Returns false when it is already downloading, downloads do not run
    /// or the session has no account folder.
    pub fn open(session: SessionId, attachment: &Attachment, cx: &mut App) -> bool {
        let Some(d) = cx.try_global::<Self>().cloned() else {
            return false;
        };
        if Self::running(session, &attachment.id, cx) {
            return false;
        }
        let Some(dir) = d.saver.open_dir(session) else {
            return false;
        };
        let Some(ext) = owncord_viewmodel::files::video_extension(attachment) else {
            return false;
        };
        let stem = attachment
            .filename
            .rsplit_once('.')
            .map_or(attachment.filename.as_str(), |(stem, _)| stem);
        let dest = open_path(&dir, &attachment.id, &format!("{stem}.{ext}"));
        let size = attachment.size;
        let done = Arc::new(AtomicU64::new(0));
        let job = fetch_for_opening(
            Arc::clone(&d.saver),
            session,
            attachment.id.clone(),
            dir,
            dest.clone(),
            size,
            Arc::clone(&done),
        );
        Self::run(&d, session, &attachment.id, size, done, job, Some(dest), cx)
    }

    #[allow(clippy::too_many_arguments)]
    fn run(
        d: &Self,
        session: SessionId,
        id: &str,
        size: u64,
        done: Arc<AtomicU64>,
        job: BoxFuture<'static, Result<u64, SaveError>>,
        then_open: Option<PathBuf>,
        cx: &mut App,
    ) -> bool {
        let Some(handle) = cx.try_global::<Tokio>().and_then(|t| t.0.handle()) else {
            return false;
        };
        if Self::running(session, id, cx) {
            return false;
        }
        let key: JobKey = (session, Arc::from(id));
        d.jobs.update(cx, |j, cx| {
            j.jobs.insert(
                key.clone(),
                Download::Running {
                    done: Arc::clone(&done),
                    size,
                },
            );
            cx.notify();
        });
        let job = handle.spawn(job);
        let jobs = d.jobs.downgrade();
        let ticks = d.jobs.downgrade();
        let timer = cx.background_executor().clone();
        // The card's progress, redrawn while the download runs.
        let progress = cx.spawn(async move |cx| {
            loop {
                timer.timer(PROGRESS_EVERY).await;
                if ticks.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        });
        cx.spawn(async move |cx| {
            let ok = matches!(job.await, Ok(Ok(_)));
            drop(progress);
            drop(jobs.update(cx, |j, cx| {
                if ok {
                    j.jobs.remove(&key);
                    if let Some(path) = &then_open {
                        cx.open_with_system(path);
                    }
                } else {
                    j.jobs.insert(key, Download::Failed);
                }
                cx.notify();
            }));
        })
        .detach();
        true
    }
}
