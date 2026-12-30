//! Audio clips in messages (UI-19, D-156): the clip is fetched whole and
//! played through an [`AudioOut`] the app provides, steered by a
//! [`Playhead`]. A short one is decoded first ([`decode_clip`]), a long one
//! while it plays ([`LongClip`], D-494). A voice message ([`VoiceClip`],
//! UI-102) is a clip that names its length and loudness.

pub(crate) mod decode;
pub(crate) mod long;
mod ogg;
mod play;
mod speed;
mod voice;
mod vorbis;
mod wav;
pub(crate) mod webm;

pub use decode::{Clip, ClipError, MAX_CLIP_SAMPLES, decode_clip};
pub use long::LongClip;
pub use play::{OUT_RATE, Playhead, fill};
pub use speed::{Speed, at_speed};
pub use voice::{BARS, VoiceClip, loudest, voice_clip};

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use owncord_transport::{MediaReply, TransportError};

use crate::images::store::BoxFuture;
use crate::types::SessionId;

/// The most bytes fetched for one clip: more than a server lets people
/// upload unless its owner raised that.
pub const MAX_CLIP_BYTES: u64 = 128 * 1024 * 1024;

/// A clip ready to play.
#[derive(Debug, Clone)]
pub enum Sound {
    /// Decoded.
    Whole(Arc<Clip>),
    /// Decoded while it plays.
    Long(Arc<LongClip>),
}

impl Sound {
    /// Opens `bytes`, as [`decode_clip`] does; `most` is how many samples
    /// (all channels) are decoded beforehand, up to [`MAX_CLIP_SAMPLES`].
    pub fn open(
        bytes: Vec<u8>,
        extension: Option<&str>,
        most: usize,
        cancel: &AtomicBool,
    ) -> Result<Self, ClipError> {
        catch_unwind(AssertUnwindSafe(|| {
            let bytes = decode::SharedBytes::new(bytes)?;
            let long = LongClip::open(bytes.clone(), extension, cancel)?;
            if !long.playable() {
                return Err(ClipError::Unsupported);
            }
            let samples = long.frames().saturating_mul(u64::from(long.channels()));
            if samples <= most.min(MAX_CLIP_SAMPLES) as u64 {
                match decode::decode(bytes, extension, cancel) {
                    // Its packets said less than they hold.
                    Err(ClipError::TooLong) => {}
                    done => return done.map(|clip| Self::Whole(Arc::new(clip))),
                }
            }
            Ok(Self::Long(Arc::new(long)))
        }))
        .unwrap_or(Err(ClipError::Corrupt))
    }

    /// How long it plays.
    pub fn duration(&self) -> Duration {
        match self {
            Self::Whole(clip) => clip.duration(),
            Self::Long(clip) => length(clip.frames(), clip.rate()),
        }
    }

    /// A stopped playhead at its start.
    pub fn playhead(&self) -> Playhead {
        match self {
            Self::Whole(clip) => Playhead::new(clip),
            Self::Long(clip) => Playhead::over(clip.frames(), clip.rate()),
        }
    }

    /// The output callback for it, from where `head` is.
    pub fn fill(&self, head: Arc<Playhead>) -> Fill {
        match self {
            Self::Whole(clip) => Box::new(fill(Arc::clone(clip), head)),
            Self::Long(clip) => long::fill(Arc::clone(clip) as _, head),
        }
    }
}

/// How long `frames` at `rate` a second play.
fn length(frames: u64, rate: u32) -> Duration {
    Duration::try_from_secs_f64(frames as f64 / f64::from(rate.max(1))).unwrap_or_default()
}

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

/// Starts fetching attachment `id` of `session` on `runtime`, then opens
/// it on a blocking thread. `hint` is the file's extension
/// ([`extension`]) for the container probe. The handle yields the clip;
/// the [`LoadJob`] stops it.
pub fn start_load(
    runtime: &tokio::runtime::Handle,
    fetch: Arc<dyn ClipFetch>,
    session: SessionId,
    id: String,
    hint: Option<String>,
) -> (LoadJob, tokio::task::JoinHandle<Result<Sound, ClipError>>) {
    let cancel = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&cancel);
    let task = runtime.spawn(async move {
        let reply = fetch
            .fetch_clip(session, id, MAX_CLIP_BYTES)
            .await
            .map_err(|_| ClipError::Fetch)?;
        tokio::task::spawn_blocking(move || {
            Sound::open(reply.bytes, hint.as_deref(), MAX_CLIP_SAMPLES, &flag)
        })
        .await
        .map_err(|_| ClipError::Corrupt)?
    });
    let job = LoadJob {
        abort: task.abort_handle(),
        cancel,
    };
    (job, task)
}
