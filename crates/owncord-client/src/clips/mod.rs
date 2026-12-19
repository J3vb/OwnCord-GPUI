//! Audio clips in messages (UI-19, D-156): the clip is fetched whole,
//! decoded off the UI thread ([`decode_clip`]) and played through an
//! [`AudioOut`] the app provides, steered by a [`Playhead`].

mod decode;
mod play;

pub use decode::{Clip, ClipError, MAX_CLIP_SAMPLES, decode_clip};
pub use play::{OUT_RATE, Playhead, fill};

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use owncord_transport::{MediaReply, TransportError};

use crate::images::store::BoxFuture;
use crate::types::SessionId;

/// The most bytes fetched for one clip.
pub const MAX_CLIP_BYTES: u64 = 64 * 1024 * 1024;

/// The fetch seam: attachment `id` of `session`, at most `cap` bytes, as an
/// automatic audio load.
pub trait ClipFetch: Send + Sync {
    /// Fetches the clip's file.
    fn fetch_clip(
        &self,
        session: SessionId,
        id: String,
        cap: u64,
    ) -> BoxFuture<'static, Result<MediaReply, TransportError>>;
}

/// An output callback: fills interleaved f32 `out`, `channels` wide, at
/// [`OUT_RATE`]. Runs on the audio thread: no locks, no allocation.
pub type Fill = Box<dyn FnMut(&mut [f32], usize) + Send + 'static>;

/// A running output; dropping it stops the sound.
pub trait AudioStream: Send {
    /// The device failed or would not open.
    fn failed(&self) -> bool;
}

/// The sound output seam (the app implements it on the default output
/// device; tests use a recording one).
pub trait AudioOut: Send + Sync {
    /// Starts `fill` on the output. Returns at once; a device that will not
    /// open shows up as [`AudioStream::failed`].
    fn start(&self, fill: Fill) -> Box<dyn AudioStream>;
}

/// The file name's extension, lowercased, as a hint for the container probe.
pub fn extension(name: &str) -> Option<String> {
    let (_, ext) = name.rsplit_once('.')?;
    (!ext.is_empty() && ext.len() <= 5).then(|| ext.to_ascii_lowercase())
}

/// A clip load running on the tokio runtime. Dropping it (or
/// [`cancel`](Self::cancel)) stops the fetch and the decode at its next
/// packet, so a clip the user moved on from holds no memory.
#[derive(Debug)]
pub struct LoadJob {
    abort: tokio::task::AbortHandle,
    cancel: Arc<AtomicBool>,
}

impl LoadJob {
    /// Stops the load.
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
        self.abort.abort();
    }
}

impl Drop for LoadJob {
    fn drop(&mut self) {
        self.cancel();
    }
}

/// Starts fetching attachment `id` of `session` on `runtime`, then decodes
/// it on a blocking thread. `hint` is the file's extension
/// ([`extension`]) for the container probe. The handle yields the clip;
/// the [`LoadJob`] stops it.
pub fn start_load(
    runtime: &tokio::runtime::Handle,
    fetch: Arc<dyn ClipFetch>,
    session: SessionId,
    id: String,
    hint: Option<String>,
) -> (LoadJob, tokio::task::JoinHandle<Result<Clip, ClipError>>) {
    let cancel = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&cancel);
    let task = runtime.spawn(async move {
        let reply = fetch
            .fetch_clip(session, id, MAX_CLIP_BYTES)
            .await
            .map_err(|_| ClipError::Fetch)?;
        tokio::task::spawn_blocking(move || decode_clip(reply.bytes, hint.as_deref(), &flag))
            .await
            .map_err(|_| ClipError::Corrupt)?
    });
    let job = LoadJob {
        abort: task.abort_handle(),
        cancel,
    };
    (job, task)
}
