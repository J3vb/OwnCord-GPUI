//! File uploads (`POST /api/v1/uploads`, `DELETE /api/v1/uploads/{id}`,
//! D-213): one multipart request over the pinned connection, its body read
//! in pieces so a file is never held in memory.

use std::io;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use futures_util::stream;
use owncord_proto::payloads::{RestError, UploadReply};
use owncord_proto::{RestErrorCode, decode_json};
use reqwest::header::{ACCEPT, AUTHORIZATION, HeaderValue, RETRY_AFTER};
use reqwest::multipart::{Form, Part};
use secrecy::SecretString;
use tokio::io::{AsyncRead, AsyncReadExt, BufReader};
use tokio::sync::watch;
use tokio::time::Instant;

use crate::error::{Phase, TransportError};
use crate::transport::Transport;
use crate::transport::rest::{MAX_ERROR_BODY_BYTES, bearer_value, read_capped};

/// The wait for the reply, in stall limits, once every byte reached the
/// server. See [`reply_wait`].
const REPLY_STALLS: u32 = 4;

/// The most of a file that may still wait in this system's buffers after its
/// last piece was handed over: twice the 4 MiB Linux gives one connection by
/// default.
const MAX_BUFFERED: u64 = 8 * 1024 * 1024;

/// The slowest uplink the wait for the reply allows for, in bytes a second.
const SLOW_UPLINK: u64 = 16 * 1024;

/// The longest an upload may take in all.
const UPLOAD_LIMIT: Duration = Duration::from_secs(6 * 60 * 60);

/// One piece of the body. Small, so a slow link still moves one well within
/// the stall limit.
const PIECE: usize = 16 * 1024;

/// Bytes read from the disk at a time.
const READ_AHEAD: usize = 256 * 1024;

/// Why an upload did not finish.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum UploadError {
    /// The file is over the server's size limit.
    #[error("the file is too large")]
    TooLarge,
    /// The server does not take this type of file.
    #[error("the file type is blocked")]
    BlockedType,
    /// Too many uploads for now.
    #[error("too many uploads")]
    RateLimited {
        /// When to try again, if the server said.
        retry_after: Option<Duration>,
    },
    /// The user's storage quota is full.
    #[error("the storage quota is full")]
    QuotaFull,
    /// The server is low on disk space.
    #[error("the server is low on disk space")]
    LowDisk,
    /// The server could not store the file.
    #[error("the server could not store the file")]
    Storage,
    /// The transfer stalled or took too long.
    #[error("the upload timed out")]
    TimedOut,
    /// The server is shutting down.
    #[error("the server is shutting down")]
    ShuttingDown,
    /// The sign-in is no longer valid.
    #[error("not signed in")]
    Unauthorized,
    /// The connection failed.
    #[error("the connection failed")]
    Network,
    /// The local file could not be read, or became shorter while it was
    /// sent.
    #[error("the file could not be read")]
    File,
    /// Any other refusal or an unusable reply, with its HTTP status.
    #[error("the server refused the upload ({0})")]
    Refused(u16),
}

impl From<TransportError> for UploadError {
    fn from(e: TransportError) -> Self {
        match e {
            TransportError::Timeout(_) => Self::TimedOut,
            _ => Self::Network,
        }
    }
}

impl UploadError {
    /// A refusal by its status and body. Too large and blocked type share
    /// one code with other bad requests, so the server's fixed wording tells
    /// them apart; the text itself is not kept.
    fn from_refusal(status: u16, retry_after: Option<Duration>, body: &[u8]) -> Self {
        let error = std::str::from_utf8(body)
            .ok()
            .and_then(|t| decode_json::<RestError>("rest error", t).ok());
        let code = error.as_ref().and_then(RestError::code);
        let says = |words: &str| error.as_ref().is_some_and(|e| e.message.contains(words));
        match (status, code) {
            (_, Some(RestErrorCode::StorageQuotaExceeded)) => Self::QuotaFull,
            (_, Some(RestErrorCode::StorageLowDisk)) => Self::LowDisk,
            (_, Some(RestErrorCode::ServerShuttingDown | RestErrorCode::ShuttingDown)) => {
                Self::ShuttingDown
            }
            (507, _) => Self::Storage,
            (413, _) => Self::TooLarge,
            (429, _) => Self::RateLimited { retry_after },
            (408, _) => Self::TimedOut,
            (401, _) => Self::Unauthorized,
            (400, _) if says("file exceeds maximum size") => Self::TooLarge,
            (400, _) if says("blocked file type") => Self::BlockedType,
            _ => Self::Refused(status),
        }
    }
}

/// What makes an uploaded sound a voice message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VoiceNote {
    /// How long it plays, 1 to 300,000 ms.
    pub duration_ms: u32,
    /// How loud it is over that length: a byte for each of at most 256
    /// slices, as base64url without padding.
    pub waveform: String,
}

/// What an upload sends: an opened file, or bytes in memory.
pub struct UploadBody {
    reader: Box<dyn AsyncRead + Send + Unpin>,
    size: u64,
    left: u64,
    voice: Option<VoiceNote>,
}

impl std::fmt::Debug for UploadBody {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UploadBody")
            .field("size", &self.size)
            .finish_non_exhaustive()
    }
}

impl UploadBody {
    /// Opens the regular file at `path`; its size is fixed from here on.
    ///
    /// # Errors
    ///
    /// [`UploadError::File`] when it cannot be opened or is not a file.
    pub async fn open(path: &Path) -> Result<Self, UploadError> {
        let unreadable = |_| UploadError::File;
        // Asked by path first: opening a pipe would wait for its writer.
        let kind = tokio::fs::metadata(path).await.map_err(unreadable)?;
        if !kind.is_file() {
            return Err(UploadError::File);
        }
        let file = tokio::fs::File::open(path).await.map_err(unreadable)?;
        let size = file.metadata().await.map_err(unreadable)?.len();
        Ok(Self {
            reader: Box::new(BufReader::with_capacity(READ_AHEAD, file)),
            size,
            left: size,
            voice: None,
        })
    }

    /// Bytes already in memory (a pasted picture).
    #[must_use]
    pub fn bytes(bytes: Arc<[u8]>) -> Self {
        let size = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
        Self {
            reader: Box::new(io::Cursor::new(bytes)),
            size,
            left: size,
            voice: None,
        }
    }

    /// The same bytes as a voice message.
    #[must_use]
    pub fn with_voice(self, note: VoiceNote) -> Self {
        Self {
            voice: Some(note),
            ..self
        }
    }

    /// What makes it a voice message, if it is one.
    #[must_use]
    pub fn voice(&self) -> Option<&VoiceNote> {
        self.voice.as_ref()
    }

    /// The whole size in bytes.
    #[must_use]
    pub fn size(&self) -> u64 {
        self.size
    }

    /// The next piece, `None` once all [`UploadBody::size`] bytes were read.
    ///
    /// # Errors
    ///
    /// The read's error, or `UnexpectedEof` when the file became shorter.
    pub async fn piece(&mut self) -> io::Result<Option<Vec<u8>>> {
        let want = usize::try_from(self.left).unwrap_or(PIECE).min(PIECE);
        if want == 0 {
            return Ok(None);
        }
        let mut piece = vec![0; want];
        let n = self.reader.read(&mut piece).await?;
        if n == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        piece.truncate(n);
        self.left = self
            .left
            .saturating_sub(u64::try_from(n).unwrap_or(u64::MAX));
        Ok(Some(piece))
    }
}

/// How far the body got.
#[derive(Clone, Copy)]
struct Moved {
    /// When the last piece was handed over.
    at: Instant,
    /// Every piece was.
    whole: bool,
    /// The local file failed.
    unreadable: bool,
}

/// The wait for the reply after the last piece of a `size`-byte file was
/// handed over. Nothing tells when the buffered rest has left, and giving up
/// before that would drop a file the server goes on to store, so the wait
/// covers sending the rest over a slow uplink.
fn reply_wait(size: u64, limit: Duration) -> Duration {
    limit * REPLY_STALLS + Duration::from_millis(size.min(MAX_BUFFERED) * 1000 / SLOW_UPLINK)
}

/// Resolves once the body of `size` bytes stood still for `limit`, or the
/// reply did not come within [`reply_wait`] after it.
async fn stalled(mut moved: watch::Receiver<Moved>, size: u64, limit: Duration) {
    loop {
        let last = *moved.borrow_and_update();
        let wait = if last.whole {
            reply_wait(size, limit)
        } else {
            limit
        };
        let until = tokio::time::sleep_until(last.at + wait);
        tokio::pin!(until);
        tokio::select! {
            () = &mut until => return,
            // An error: the body is gone with its last piece; only the
            // clock is left.
            changed = moved.changed() => if changed.is_err() {
                until.await;
                return;
            },
        }
    }
}

/// The name a file goes up under: without any folder, as either platform
/// writes one, and with `_` for each control character.
#[must_use]
pub fn upload_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or_default();
    if base.is_empty() {
        return "file".to_owned();
    }
    base.replace(char::is_control, "_")
}

fn is_upload_id(id: &str) -> bool {
    !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

/// A picture somebody, or a group, is drawn with: each has a route that
/// takes one and removes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PicturePlace {
    /// The signed-in user's profile picture.
    Avatar,
    /// The strip on the signed-in user's profile card.
    Banner,
    /// The icon of the group DM with this channel id.
    GroupIcon(i64),
}

impl PicturePlace {
    fn path(self) -> String {
        match self {
            Self::Avatar => "/api/v1/users/me/avatar".into(),
            Self::Banner => "/api/v1/users/me/banner".into(),
            Self::GroupIcon(channel) => format!("/api/v1/dms/{channel}/icon"),
        }
    }
}

impl Transport {
    /// Uploads `body` as `name` (its base name only). `sent` counts the
    /// body's bytes as they are handed to the connection. Dropping the
    /// future ends the request; the server then keeps nothing unless it had
    /// already read the whole body.
    ///
    /// # Errors
    ///
    /// [`UploadError`]; [`UploadError::TimedOut`] when no byte moves for
    /// `TransportOptions::upload_stall`.
    pub async fn upload(
        &self,
        name: &str,
        body: UploadBody,
        bearer: &SecretString,
        sent: Arc<AtomicU64>,
    ) -> Result<UploadReply, UploadError> {
        let (status, reply) = self
            .post_file("/api/v1/uploads", name, body, bearer, sent)
            .await?;
        std::str::from_utf8(&reply)
            .ok()
            .and_then(|t| decode_json::<UploadReply>("upload reply", t).ok())
            .filter(|r| is_upload_id(&r.id))
            .ok_or(UploadError::Refused(status))
    }

    /// Uploads `body` as the picture at `place`. The server tells everyone,
    /// this client included, with an event, so its reply is not read.
    ///
    /// # Errors
    ///
    /// As [`Transport::upload`]; [`UploadError::Refused`] with 404 or 405
    /// from a server that stores no files.
    pub async fn set_picture(
        &self,
        place: PicturePlace,
        body: UploadBody,
        bearer: &SecretString,
    ) -> Result<(), UploadError> {
        self.post_file(&place.path(), "picture", body, bearer, Arc::default())
            .await
            .map(drop)
    }

    /// Removes the picture at `place`; one that is not there is no error.
    ///
    /// # Errors
    ///
    /// As [`Transport::set_picture`].
    pub async fn remove_picture(
        &self,
        place: PicturePlace,
        bearer: &SecretString,
    ) -> Result<(), UploadError> {
        let path = place.path();
        let gone = self.delete(&path, Some(bearer), Some(MAX_ERROR_BODY_BYTES));
        match gone.await {
            Ok(_) => Ok(()),
            Err(TransportError::Http { status, .. }) => {
                Err(UploadError::from_refusal(status, None, &[]))
            }
            Err(e) => Err(e.into()),
        }
    }

    /// Posts `body` as the one `file` part of `path`, and returns the status
    /// and body of a reply that says yes.
    async fn post_file(
        &self,
        path: &str,
        name: &str,
        body: UploadBody,
        bearer: &SecretString,
        sent: Arc<AtomicU64>,
    ) -> Result<(u16, Vec<u8>), UploadError> {
        let mut url = self.addr().resolve(path)?;
        if let Some(note) = &body.voice {
            url.query_pairs_mut()
                .append_pair("voice_duration_ms", &note.duration_ms.to_string())
                .append_pair("voice_waveform", &note.waveform);
        }
        let size = body.size();
        let (moved_tx, moved) = watch::channel(Moved {
            at: Instant::now(),
            whole: size == 0,
            unreadable: false,
        });
        let pieces = stream::unfold(Some((body, moved_tx, sent)), |state| async move {
            let (mut body, moved, sent) = state?;
            match body.piece().await {
                Ok(None) => None,
                Ok(Some(piece)) => {
                    let n = u64::try_from(piece.len()).unwrap_or(u64::MAX);
                    sent.fetch_add(n, Ordering::Relaxed);
                    let whole = body.left == 0;
                    moved.send_modify(|m| {
                        m.at = Instant::now();
                        m.whole = whole;
                    });
                    Some((Ok(piece), Some((body, moved, sent))))
                }
                Err(e) => {
                    moved.send_modify(|m| m.unreadable = true);
                    Some((Err(e), None))
                }
            }
        });
        let part = Part::stream_with_length(reqwest::Body::wrap_stream(pieces), size)
            .file_name(upload_name(name));
        let request = self
            .http()
            .post(url)
            .header(ACCEPT, HeaderValue::from_static("application/json"))
            .header(AUTHORIZATION, bearer_value(bearer)?)
            .timeout(UPLOAD_LIMIT)
            .multipart(Form::new().part("file", part));
        let exchange = async {
            let mut response = request.send().await.map_err(|e| {
                if moved.borrow().unreadable {
                    UploadError::File
                } else {
                    TransportError::from_reqwest(&e, Phase::Request).into()
                }
            })?;
            let status = response.status().as_u16();
            let retry_after = response
                .headers()
                .get(RETRY_AFTER)
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.trim().parse().ok())
                .map(Duration::from_secs);
            let body = read_capped(&mut response, MAX_ERROR_BODY_BYTES).await;
            if !(200..300).contains(&status) {
                let body = body.unwrap_or_default();
                return Err(UploadError::from_refusal(status, retry_after, &body));
            }
            Ok((status, body?))
        };
        // Cancel safety: the loser is dropped for good; dropping `exchange`
        // ends the request.
        tokio::select! {
            reply = exchange => reply,
            () = stalled(moved.clone(), size, self.options().upload_stall) => Err(UploadError::TimedOut),
        }
    }

    /// Withdraws an upload no message holds; its space counts as free again
    /// at once.
    ///
    /// # Errors
    ///
    /// [`TransportError::ForeignOrigin`] for an id that cannot name an
    /// upload, or any other [`TransportError`] (404: already gone or sent).
    pub async fn withdraw_upload(
        &self,
        id: &str,
        bearer: &SecretString,
    ) -> Result<(), TransportError> {
        if !is_upload_id(id) {
            return Err(TransportError::ForeignOrigin);
        }
        self.delete(
            &format!("/api/v1/uploads/{id}"),
            Some(bearer),
            Some(MAX_ERROR_BODY_BYTES),
        )
        .await
        .map(drop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_reply_wait_covers_what_is_still_buffered() {
        let limit = Duration::from_secs(30);
        assert_eq!(reply_wait(0, limit), Duration::from_secs(120));
        assert_eq!(reply_wait(1024 * 1024, limit), Duration::from_secs(184));
        let most = Duration::from_secs(632);
        assert_eq!(reply_wait(MAX_BUFFERED, limit), most);
        assert_eq!(reply_wait(u64::MAX, limit), most);
    }

    #[test]
    fn upload_names_are_normalised() {
        assert_eq!(upload_name("/home/me/a b.png"), "a b.png");
        assert_eq!(upload_name(r"C:\Users\me\a.png"), "a.png");
        assert_eq!(upload_name("a.png"), "a.png");
        assert_eq!(upload_name("folder/"), "file");
        assert_eq!(upload_name("a\r\nb\0\u{7f}\u{85}.png"), "a__b___.png");
    }

    #[test]
    fn refusals_are_typed() {
        let wait = Some(Duration::from_secs(7));
        for (status, code, message, want) in [
            (
                400,
                "BAD_REQUEST",
                "upload rejected: file exceeds maximum size of 5 MB",
                UploadError::TooLarge,
            ),
            (413, "PAYLOAD_TOO_LARGE", "", UploadError::TooLarge),
            (
                400,
                "BAD_REQUEST",
                "upload rejected: blocked file type: .bat",
                UploadError::BlockedType,
            ),
            (400, "BAD_REQUEST", "missing", UploadError::Refused(400)),
            (
                429,
                "RATE_LIMITED",
                "",
                UploadError::RateLimited { retry_after: wait },
            ),
            (507, "STORAGE_QUOTA_EXCEEDED", "", UploadError::QuotaFull),
            (507, "STORAGE_LOW_DISK", "", UploadError::LowDisk),
            (507, "STORAGE_ERROR", "", UploadError::Storage),
            (408, "TRANSFER_TIMED_OUT", "", UploadError::TimedOut),
            (503, "SERVER_SHUTTING_DOWN", "", UploadError::ShuttingDown),
            (401, "UNAUTHORIZED", "", UploadError::Unauthorized),
            (500, "INTERNAL_ERROR", "", UploadError::Refused(500)),
        ] {
            let body = format!(r#"{{"error":"{code}","message":"{message}"}}"#);
            let got = UploadError::from_refusal(status, wait, body.as_bytes());
            assert_eq!(got, want, "{status} {code}");
        }
        assert_eq!(
            UploadError::from_refusal(502, None, b"<html>"),
            UploadError::Refused(502)
        );
    }

    #[test]
    fn an_id_is_one_path_segment() {
        assert!(is_upload_id("a1b2-c3"));
        for id in ["", "../x", "a/b", "a%2f", "a?b"] {
            assert!(!is_upload_id(id), "{id}");
        }
    }
}
