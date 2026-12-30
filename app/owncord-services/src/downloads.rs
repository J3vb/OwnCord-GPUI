//! Downloads the user asked for (UI-19): the save dialog, then the file
//! streams to the chosen path on the tokio runtime while its card shows the
//! progress. One download per file at a time: a second click while one runs
//! does nothing. A running one can be stopped, which leaves no file. A video
//! this client cannot play opens in the system's player (D-157): it downloads
//! into the account's cache first, or opens at once when it is already there.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use gpui::{App, AppContext as _, AsyncApp, Entity, Global, Task};
use owncord_bridge::{Tokio, spawn_tokio};
use owncord_client::downloads::{
    FileSaver, Progress, SaveError, downloads_dir, fetch_for_opening, image_file_name,
    offered_to_open, open_path, save_bytes, shown_file_name, with_offered_ending,
};
use owncord_client::images::BoxFuture;
use owncord_client::types::{Attachment, SessionId};
use tokio::task::AbortHandle;

use owncord_ui::{Key, Text, Toast, ToastKind, UserText};
use owncord_viewmodel::media_layout::is_picture;

use crate::Pictures;

/// Why a download did not finish.
pub fn failure_text(why: SaveError) -> Text {
    match why {
        SaveError::Network(Some(status)) => {
            Text::new(Key::DownloadFailedStatus).arg("status", status.to_string())
        }
        SaveError::Network(None) | SaveError::NoSession => Text::new(Key::DownloadNoConnection),
        SaveError::TooLarge => Text::new(Key::DownloadTooLarge),
        SaveError::Disk => Text::new(Key::DownloadNotWritten),
        // A stopped download shows nothing; no card asks for its words.
        SaveError::NotAFile | SaveError::Stopped => Text::new(Key::DownloadFailed),
    }
}

/// How often a card redraws its progress while a download runs.
const PROGRESS_EVERY: Duration = Duration::from_millis(250);

/// How long the notice of a saved file stays.
const SAVED_SHOWN: Duration = Duration::from_secs(10);

/// A file's download, as its card shows it.
#[derive(Debug, Clone)]
pub enum Download {
    /// Running: bytes written so far and the file's size.
    Running {
        /// Bytes on disk so far, and the way to stop.
        progress: Arc<Progress>,
        /// The size the server gave.
        size: u64,
        /// Ends the task that downloads; `None` while a picture from
        /// another site is fetched, which cannot be stopped.
        task: Option<AbortHandle>,
    },
    /// The last try failed.
    Failed(SaveError),
}

impl Download {
    /// Percent done, 0 to 100, while running.
    pub fn percent(&self) -> Option<u8> {
        match self {
            Self::Running { progress, size, .. } => {
                let done = progress.done();
                let pct = done.saturating_mul(100).checked_div(*size).unwrap_or(0);
                Some(u8::try_from(pct.min(100)).unwrap_or(100))
            }
            Self::Failed(_) => None,
        }
    }
}

/// What follows the end of a download.
enum After {
    /// The card shows how it went; a notice offers the saved file.
    Card(PathBuf),
    /// A picture has no card: a notice also says why it failed.
    Tell(PathBuf),
    /// Opens the file in the system's player.
    Open(PathBuf),
}

type JobKey = (SessionId, Arc<str>);

/// The downloads that run or failed, by session and attachment id.
#[derive(Default)]
pub struct DownloadJobs {
    jobs: HashMap<JobKey, Download>,
    /// The jobs that save a file the user picked a place for; the others
    /// fetch a video to open it.
    saves: HashSet<JobKey>,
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

/// No save dialog on this system (a desktop without a file portal).
fn no_dialog(cx: &mut App) {
    Toast::new(ToastKind::Error, Text::new(Key::SaveUnavailable)).show(cx);
}

/// The download ran on when the user went to another server: so does this.
fn tell(why: SaveError, cx: &mut App) {
    Toast::new(ToastKind::Error, failure_text(why))
        .sticky()
        .show(cx);
}

/// The file is where the user asked for it: open it, or show where it is.
/// A program is only shown, never started from here.
pub(crate) fn saved(path: &Path, cx: &mut App) {
    let name = path.file_name().map_or_else(String::new, |n| {
        UserText::new(n.to_string_lossy().into_owned())
            .0
            .to_string()
    });
    let mut toast = Toast::new(
        ToastKind::Success,
        Text::new(Key::DownloadSaved).arg("name", name),
    );
    if offered_to_open(path) {
        let open = path.to_owned();
        toast = toast.action(Text::new(Key::DownloadOpen), move |_, cx| {
            cx.open_with_system(&open);
        });
    }
    let shown = path.to_owned();
    toast
        .action(Text::new(Key::DownloadShowInFolder), move |_, cx| {
            cx.reveal_path(&shown);
        })
        .lasting(SAVED_SHOWN)
        .closable()
        .show(cx);
}

impl Downloads {
    /// The jobs to observe, if downloads run.
    pub fn jobs(cx: &App) -> Option<Entity<DownloadJobs>> {
        cx.try_global::<Self>().map(|d| d.jobs.clone())
    }

    /// Whether the last download of attachment `id` was a save.
    pub fn saving(session: SessionId, id: &str, cx: &App) -> bool {
        cx.try_global::<Self>()
            .is_some_and(|d| d.jobs.read(cx).saves.contains(&(session, Arc::from(id))))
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
        let name = shown_file_name(&attachment.filename);
        let chosen = cx.prompt_for_new_path(&downloads_dir(), Some(&name));
        let (id, size) = (attachment.id.clone(), attachment.size);
        let picture = is_picture(attachment);
        cx.spawn(async move |cx| match chosen.await {
            Ok(Ok(Some(dest))) => {
                let dest = named(dest, name, cx).await;
                cx.update(|cx| {
                    let after = if picture {
                        After::Tell(dest.clone())
                    } else {
                        After::Card(dest.clone())
                    };
                    Self::save_then(session, &id, size, dest, after, cx);
                });
            }
            Ok(Err(_)) => cx.update(no_dialog),
            Ok(Ok(None)) | Err(_) => {}
        })
        .detach();
    }

    /// Fetches the image at `url` on another site through the broker, asks
    /// where to save it (offering `name`), then writes it there. The caller
    /// has the user's consent (UI-21). Its download goes by the URL.
    pub fn save_external(session: SessionId, url: &Arc<str>, name: &str, cx: &mut App) {
        let (Some(d), Some(fetch), Some(handle)) = (
            cx.try_global::<Self>().cloned(),
            Pictures::fetcher(cx),
            cx.try_global::<Tokio>().and_then(|t| t.0.handle()),
        ) else {
            return;
        };
        if Self::running(session, url, cx) {
            return;
        }
        let (url, name) = (Arc::clone(url), name.to_owned());
        // A second click during the fetch does nothing.
        d.jobs.update(cx, |j, cx| {
            let fetching = Download::Running {
                progress: Arc::default(),
                size: 0,
                task: None,
            };
            j.jobs.insert((session, Arc::clone(&url)), fetching);
            cx.notify();
        });
        let bytes = {
            let url = Arc::clone(&url);
            handle.spawn(async move { fetch.external(session, url).await })
        };
        cx.spawn(async move |cx| {
            let Ok(Ok(bytes)) = bytes.await else {
                d.jobs.update(cx, |j, cx| {
                    let failed = Download::Failed(SaveError::Network(None));
                    j.jobs.insert((session, url), failed);
                    cx.notify();
                });
                cx.update(|cx| tell(SaveError::Network(None), cx));
                return;
            };
            d.jobs.update(cx, |j, cx| {
                j.jobs.remove(&(session, Arc::clone(&url)));
                cx.notify();
            });
            let name = image_file_name(&name, &bytes);
            let chosen = cx.update(|cx| cx.prompt_for_new_path(&downloads_dir(), Some(&name)));
            match chosen.await {
                Ok(Ok(Some(dest))) => {
                    let dest = named(dest, name, cx).await;
                    cx.update(|cx| {
                        let size = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
                        let progress = Arc::<Progress>::default();
                        let after = After::Tell(dest.clone());
                        let job = save_bytes(bytes, dest, Arc::clone(&progress));
                        Self::run(&d, session, &url, size, progress, job, after, cx);
                    });
                }
                Ok(Err(_)) => cx.update(no_dialog),
                Ok(Ok(None)) | Err(_) => {}
            }
        })
        .detach();
    }

    /// Stops the running download of attachment `id` of `session`: its card
    /// goes back to its size and no file is left. Nothing happens once the
    /// file is being put in its place.
    pub fn cancel(session: SessionId, id: &str, cx: &mut App) {
        let Some(d) = cx.try_global::<Self>().cloned() else {
            return;
        };
        let key: JobKey = (session, Arc::from(id));
        d.jobs.update(cx, |j, cx| {
            let Some(Download::Running {
                progress,
                task: Some(task),
                ..
            }) = j.jobs.get(&key)
            else {
                return;
            };
            if progress.stop() {
                task.abort();
                j.jobs.remove(&key);
                cx.notify();
            }
        });
    }

    fn running(session: SessionId, id: &str, cx: &App) -> bool {
        matches!(Self::state(session, id, cx), Some(Download::Running { .. }))
    }

    /// Downloads attachment `id` of `session` (`size` bytes) to `dest`.
    /// Returns false when that file is already downloading or downloads do
    /// not run.
    pub fn save_to(session: SessionId, id: &str, size: u64, dest: PathBuf, cx: &mut App) -> bool {
        let after = After::Card(dest.clone());
        Self::save_then(session, id, size, dest, after, cx)
    }

    fn save_then(
        session: SessionId,
        id: &str,
        size: u64,
        dest: PathBuf,
        after: After,
        cx: &mut App,
    ) -> bool {
        let Some(d) = cx.try_global::<Self>().cloned() else {
            return false;
        };
        if Self::running(session, id, cx) {
            return false;
        }
        let progress = Arc::<Progress>::default();
        let job = d
            .saver
            .save(session, id.to_owned(), dest, Arc::clone(&progress));
        Self::run(&d, session, id, size, progress, job, after, cx)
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
        let progress = Arc::<Progress>::default();
        let job = fetch_for_opening(
            Arc::clone(&d.saver),
            session,
            attachment.id.clone(),
            dir,
            dest.clone(),
            size,
            Arc::clone(&progress),
        );
        Self::run(
            &d,
            session,
            &attachment.id,
            size,
            progress,
            job,
            After::Open(dest),
            cx,
        )
    }

    #[expect(clippy::too_many_arguments, reason = "one call site")]
    fn run(
        d: &Self,
        session: SessionId,
        id: &str,
        size: u64,
        progress: Arc<Progress>,
        job: BoxFuture<'static, Result<u64, SaveError>>,
        after: After,
        cx: &mut App,
    ) -> bool {
        let Some(handle) = cx.try_global::<Tokio>().and_then(|t| t.0.handle()) else {
            return false;
        };
        if Self::running(session, id, cx) {
            return false;
        }
        let key: JobKey = (session, Arc::from(id));
        let job = handle.spawn(job);
        d.jobs.update(cx, |j, cx| {
            if matches!(after, After::Open(_)) {
                j.saves.remove(&key);
            } else {
                j.saves.insert(key.clone());
            }
            j.jobs.insert(
                key.clone(),
                Download::Running {
                    progress: Arc::clone(&progress),
                    size,
                    task: Some(job.abort_handle()),
                },
            );
            cx.notify();
        });
        let jobs = d.jobs.downgrade();
        let ticks = d.jobs.downgrade();
        let timer = cx.background_executor().clone();
        // The card's progress, redrawn while the download runs.
        let redraw = cx.spawn(async move |cx| {
            loop {
                timer.timer(PROGRESS_EVERY).await;
                if ticks.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        });
        cx.spawn(async move |cx| {
            // The job's own end is not waited for without its runtime.
            let done = job.await.unwrap_or(Err(SaveError::NoSession));
            drop(redraw);
            // The key may already belong to a newer try of the same file.
            if progress.stopped() {
                return;
            }
            drop(jobs.update(cx, |j, cx| {
                match done {
                    Ok(_) => {
                        j.jobs.remove(&key);
                        match &after {
                            After::Open(path) => cx.open_with_system(path),
                            After::Card(path) | After::Tell(path) => saved(path, cx),
                        }
                    }
                    Err(why) => {
                        j.jobs.insert(key, Download::Failed(why));
                        if matches!(after, After::Tell(_)) {
                            tell(why, cx);
                        }
                    }
                }
                cx.notify();
            }));
        })
        .detach();
        true
    }
}

/// The file to write for the name picked in a save window that offered
/// `offered`. The Windows window adds no ending to a name typed without one;
/// on Linux a name without an ending is a name like any other.
async fn named(dest: PathBuf, offered: String, cx: &AsyncApp) -> PathBuf {
    if !cfg!(windows) {
        return dest;
    }
    cx.background_spawn(async move { with_offered_ending(dest, &offered) })
        .await
}

/// Writes `bytes` to `dest` on the client's runtime.
pub(crate) fn write(bytes: Arc<Vec<u8>>, dest: PathBuf, cx: &mut App) -> Task<bool> {
    if !cx.has_global::<Tokio>() {
        return Task::ready(false);
    }
    let job = save_bytes(bytes, dest, Arc::default());
    let task = spawn_tokio(cx, job);
    cx.spawn(async move |_| matches!(task.await, Ok(Ok(_))))
}
