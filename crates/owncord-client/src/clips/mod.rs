//! Audio clips in messages (UI-19, D-156): the clip is fetched whole,
//! decoded off the UI thread ([`decode_clip`]) and played through an
//! [`AudioOut`] the app provides, steered by a [`Playhead`].

mod decode;
mod play;

pub use decode::{Clip, ClipError, MAX_CLIP_SAMPLES, decode_clip};
pub use play::{OUT_RATE, Playhead, fill};

use std::sync::Arc;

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

/// Fetches attachment `id` of `session` and decodes it on a blocking
/// thread. `hint` is the file's extension ([`extension`]) for the
/// container probe. Runs on the tokio runtime.
pub async fn load(
    fetch: Arc<dyn ClipFetch>,
    session: SessionId,
    id: String,
    hint: Option<String>,
) -> Result<Clip, ClipError> {
    let reply = fetch
        .fetch_clip(session, id, MAX_CLIP_BYTES)
        .await
        .map_err(|_| ClipError::Fetch)?;
    tokio::task::spawn_blocking(move || decode_clip(reply.bytes, hint.as_deref()))
        .await
        .map_err(|_| ClipError::Corrupt)?
}
