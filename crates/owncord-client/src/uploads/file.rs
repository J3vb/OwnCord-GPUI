//! What is uploaded, and the server's rules for it. Ported from the current
//! client (J3vb/OwnCord, `Client/src/features/messaging/attachmentTtl.ts`,
//! `spoilerAttachment.ts` and `composer/inputShared.ts`).

use std::io::Read as _;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use super::{Coming, UploadFailure};
use crate::images::{DecodedImage, Fit, bmp_to_png, decode, is_bmp, photo};
use owncord_proto::payloads::UploadPolicy;
use owncord_transport::{UploadBody, UploadError, VoiceNote, upload_name};

/// A file whose name starts with this is a spoiler: nothing else in the
/// protocol says so.
const SPOILER_PREFIX: &str = "SPOILER_";

/// How long an unsent upload is trusted when the server does not say: a
/// margin under the hour after which an older server deletes it.
const DEFAULT_TRUSTED_MS: u64 = 50 * 60 * 1000;

/// The largest local picture that gets a preview (the current client's
/// `MAX_IMAGE_PREVIEW_BYTES`).
const MAX_PREVIEW_BYTES: u64 = 15 * 1024 * 1024;

/// The bytes of a file: on disk, or in memory (a pasted picture).
#[derive(Clone, PartialEq, Eq)]
pub enum UploadData {
    /// Read in pieces while it uploads; only a photo is read whole, to take
    /// its place and camera data out.
    Path(PathBuf),
    /// Held until the file is sent or removed.
    Bytes(Arc<[u8]>),
    /// A copied picture without compression; a PNG of it goes up.
    Bitmap(Bitmap),
    /// A recorded voice message.
    Voice(Arc<[u8]>, VoiceNote),
    /// Not here yet: the file keeps its place, and its upload waits.
    Coming(Coming),
}

/// A bitmap from the clipboard (a Windows screen capture). Its PNG is made
/// when it is first needed, by the upload or the preview, and takes its
/// place.
#[derive(Clone)]
pub struct Bitmap(Arc<Copied>);

struct Copied {
    /// Empty once the PNG was made.
    bitmap: Mutex<Vec<u8>>,
    /// `None` in it: the bitmap was damaged.
    png: OnceLock<Option<Arc<[u8]>>>,
}

impl Bitmap {
    /// Gives `bytes` back when they are no bitmap, or one over the limits of
    /// [`decode()`].
    pub fn new(bytes: Vec<u8>) -> Result<Self, Vec<u8>> {
        if !is_bmp(&bytes) {
            return Err(bytes);
        }
        Ok(Self(Arc::new(Copied {
            bitmap: Mutex::new(bytes),
            png: OnceLock::new(),
        })))
    }

    /// `None` when the bitmap is damaged. Encodes in place: call it off the
    /// UI thread.
    fn png(&self) -> Option<Arc<[u8]>> {
        let made = self.0.png.get_or_init(|| {
            let held = self.0.bitmap.lock();
            let mut bitmap = held.unwrap_or_else(PoisonError::into_inner);
            bmp_to_png(&std::mem::take(&mut *bitmap)).map(Arc::from)
        });
        made.clone()
    }

    /// The size of the PNG, once it was made.
    fn size(&self) -> Option<u64> {
        let png = self.0.png.get()?.as_ref()?;
        u64::try_from(png.len()).ok()
    }
}

impl PartialEq for Bitmap {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for Bitmap {}

impl std::fmt::Debug for Bitmap {
    /// Never the picture (LOG-1).
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Bitmap")
    }
}

impl std::fmt::Debug for UploadData {
    /// Neither the path nor the bytes (LOG-1).
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Path(_) => f.write_str("Path"),
            Self::Bytes(b) => write!(f, "Bytes({})", b.len()),
            Self::Bitmap(b) => b.fmt(f),
            Self::Voice(b, _) => write!(f, "Voice({})", b.len()),
            Self::Coming(_) => f.write_str("Coming"),
        }
    }
}

impl UploadData {
    /// The size, when it takes no disk access or encoding to know.
    pub(super) fn known_size(&self) -> Option<u64> {
        match self {
            Self::Path(_) => None,
            Self::Bitmap(b) => b.size(),
            Self::Bytes(b) | Self::Voice(b, _) => u64::try_from(b.len()).ok(),
            Self::Coming(c) => c.here()?.known_size(),
        }
    }

    /// Whether its bytes are there to be read.
    pub fn is_here(&self) -> bool {
        match self {
            Self::Coming(c) => c.here().is_some(),
            _ => true,
        }
    }

    /// The picture in it, scaled down to `fit`, within the limits of
    /// [`decode()`]; `None` when it holds none, or one over 15 MiB. Reads and
    /// decodes in place: call it off the UI thread.
    pub fn preview(&self, fit: Fit) -> Option<DecodedImage> {
        let (from_disk, png);
        let bytes: &[u8] = match self {
            Self::Bitmap(b) => {
                png = b.png()?;
                &png
            }
            Self::Bytes(b) | Self::Voice(b, _) => b,
            Self::Coming(c) => return c.here()?.preview(fit),
            Self::Path(path) => {
                // Asked before opening: opening a pipe waits for its writer.
                let meta = std::fs::metadata(path).ok()?;
                if !meta.is_file() || meta.len() > MAX_PREVIEW_BYTES {
                    return None;
                }
                let mut all = Vec::new();
                std::fs::File::open(path)
                    .ok()?
                    .take(MAX_PREVIEW_BYTES)
                    .read_to_end(&mut all)
                    .ok()?;
                from_disk = all;
                &from_disk
            }
        };
        if u64::try_from(bytes.len()).ok()? > MAX_PREVIEW_BYTES {
            return None;
        }
        decode(bytes, Some(fit)).ok()
    }

    pub(super) async fn open(&self) -> Result<UploadBody, UploadFailure> {
        match self {
            Self::Path(p) => {
                let as_it_is = UploadBody::open(p).await?;
                let p = p.clone();
                let photo = tokio::task::spawn_blocking(move || photo::cleaned_file(&p)).await;
                let photo = photo.map_err(|_| UploadError::File)?;
                Ok(match photo.map_err(|_| UploadError::File)? {
                    Some(photo) => UploadBody::bytes(photo.into()),
                    None => as_it_is,
                })
            }
            Self::Bytes(b) if photo::is_photo(b) => {
                let b = Arc::clone(b);
                let photo = tokio::task::spawn_blocking(move || photo::cleaned(&b)).await;
                let photo = photo.ok().flatten().ok_or(UploadError::File)?;
                Ok(UploadBody::bytes(photo.into()))
            }
            Self::Bytes(b) => Ok(UploadBody::bytes(Arc::clone(b))),
            Self::Bitmap(b) => {
                let b = b.clone();
                let png = tokio::task::spawn_blocking(move || b.png()).await;
                let png = png.ok().flatten().ok_or(UploadError::File)?;
                Ok(UploadBody::bytes(png))
            }
            Self::Voice(b, note) => Ok(UploadBody::bytes(Arc::clone(b)).with_voice(note.clone())),
            Self::Coming(c) => {
                let data = c.arrived().await.ok_or(UploadFailure::NeverCame)?;
                Box::pin(data.open()).await
            }
        }
    }
}

/// A file to attach.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UploadFile {
    /// The name others see.
    pub name: String,
    /// Its bytes.
    pub data: UploadData,
}

impl UploadFile {
    /// The file at `path`, named as it is there (normalised by
    /// [`upload_name`]); `None` for a path without
    /// a file name.
    pub fn at(path: PathBuf) -> Option<Self> {
        let name = upload_name(&path.file_name()?.to_string_lossy());
        Some(Self {
            name,
            data: UploadData::Path(path),
        })
    }

    /// Why `policy` does not take it, as far as its size is known.
    pub fn refused_by(&self, policy: &UploadPolicy) -> Option<UploadFailure> {
        refusal(&self.name, self.data.known_size().unwrap_or(0), policy)
    }
}

/// Whether a file named `name` may have an [`UploadData::preview`]; its
/// bytes decide.
pub fn has_preview(name: &str) -> bool {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
    matches!(
        ext.as_deref(),
        Some("png" | "jpg" | "jpeg" | "gif" | "webp")
    )
}

/// Whether `name` marks its file as a spoiler (the prefix alone does not).
pub fn is_spoiler_name(name: &str) -> bool {
    name.strip_prefix(SPOILER_PREFIX)
        .is_some_and(|rest| !rest.is_empty())
}

/// `name` without its spoiler mark, as people read it.
pub fn plain_name(name: &str) -> &str {
    if is_spoiler_name(name) {
        name.strip_prefix(SPOILER_PREFIX).unwrap_or(name)
    } else {
        name
    }
}

/// `name` with the mark added, or taken off once.
pub(super) fn toggled_spoiler_name(name: &str) -> String {
    if is_spoiler_name(name) {
        plain_name(name).to_owned()
    } else {
        format!("{SPOILER_PREFIX}{name}")
    }
}

/// The extension `policy` refuses `name` for (empty for a name without one),
/// or `None` when it is allowed. As the server: case-insensitive, the last
/// extension only, trailing dots and spaces ignored.
pub(super) fn refused_extension(name: &str, policy: &UploadPolicy) -> Option<String> {
    let name = name.to_lowercase();
    let ext = name
        .trim_end_matches(['.', ' '])
        .rsplit_once('.')
        .map_or("", |(_, e)| e.trim());
    let listed = |list: &[String]| list.iter().any(|e| e == ext);
    let allowed = policy.allowed_extensions.is_empty() || listed(&policy.allowed_extensions);
    (listed(&policy.blocked_extensions) || !allowed).then(|| ext.to_owned())
}

/// The name of the file a text becomes that is too long for a message.
pub const LONG_TEXT_FILE: &str = "message.txt";

/// Whether `policy` lets a text of `bytes` go up as [`LONG_TEXT_FILE`].
pub fn takes_long_text(bytes: usize, policy: &UploadPolicy) -> bool {
    u64::try_from(bytes).is_ok_and(|n| n <= policy.max_upload_bytes)
        && refused_extension(LONG_TEXT_FILE, policy).is_none()
}

/// Why `policy` does not take a file of `size` bytes named `name`.
pub(super) fn refusal(name: &str, size: u64, policy: &UploadPolicy) -> Option<UploadFailure> {
    let max = policy.max_upload_bytes;
    match refused_extension(name, policy) {
        Some(extension) => Some(UploadFailure::BlockedType { extension }),
        // `0`: no uploads at all, which is no matter of size.
        None if max > 0 && size > max => Some(UploadFailure::TooLarge { max }),
        None => None,
    }
}

/// How long an unsent upload is trusted: a sixth under what the server says.
pub(super) fn trusted_for_ms(policy: &UploadPolicy) -> u64 {
    match policy.staged_lifetime_seconds {
        None | Some(0) => DEFAULT_TRUSTED_MS,
        Some(s) => s.saturating_mul(1000) / 6 * 5,
    }
}

#[cfg(test)]
#[expect(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]
mod tests {
    use super::*;

    fn policy(blocked: &[&str], allowed: &[&str], lifetime: Option<u64>) -> UploadPolicy {
        let list = |l: &[&str]| l.iter().map(|e| (*e).to_owned()).collect();
        UploadPolicy {
            max_upload_bytes: 1,
            blocked_extensions: list(blocked),
            allowed_extensions: list(allowed),
            thumbnails: false,
            staged_lifetime_seconds: lifetime,
        }
    }

    #[test]
    fn the_last_extension_decides() {
        let p = policy(&["bat"], &[], None);
        for name in ["report.pdf.bat", "A.BAT", "a.bat. .", "a. bat"] {
            assert_eq!(
                refused_extension(name, &p).as_deref(),
                Some("bat"),
                "{name}"
            );
        }
        for name in ["report.bat.pdf", "bat", "a"] {
            assert_eq!(refused_extension(name, &p), None, "{name}");
        }
        let only = policy(&[], &["png"], None);
        assert_eq!(refused_extension("a.PNG", &only), None);
        assert_eq!(refused_extension("a.jpg", &only).as_deref(), Some("jpg"));
        assert_eq!(refused_extension("README", &only).as_deref(), Some(""));
    }

    #[test]
    fn a_spoiler_is_a_name_prefix() {
        assert_eq!(toggled_spoiler_name("a.png"), "SPOILER_a.png");
        assert_eq!(toggled_spoiler_name("SPOILER_a.png"), "a.png");
        assert_eq!(toggled_spoiler_name("SPOILER_SPOILER_a"), "SPOILER_a");
        assert_eq!(toggled_spoiler_name("SPOILER_"), "SPOILER_SPOILER_");
        assert!(is_spoiler_name("SPOILER_a.png"));
        assert_eq!(plain_name("SPOILER_SPOILER_a"), "SPOILER_a");
        assert_eq!(plain_name("SPOILER_"), "SPOILER_");
        assert!(!is_spoiler_name("SPOILER_") && !is_spoiler_name("spoiler_a"));
    }

    #[test]
    fn an_upload_is_trusted_for_five_sixths_of_its_lifetime() {
        assert_eq!(trusted_for_ms(&policy(&[], &[], None)), 3_000_000);
        assert_eq!(trusted_for_ms(&policy(&[], &[], Some(0))), 3_000_000);
        assert_eq!(trusted_for_ms(&policy(&[], &[], Some(3600))), 3_000_000);
        assert_eq!(trusted_for_ms(&policy(&[], &[], Some(86_400))), 72_000_000);
    }

    /// Its size is not known before the PNG is made, so a large bitmap is
    /// not refused for it.
    #[tokio::test]
    async fn a_bitmap_goes_up_as_a_png() {
        let mut bmp = std::io::Cursor::new(Vec::new());
        image::RgbaImage::new(32, 16)
            .write_to(&mut bmp, image::ImageFormat::Bmp)
            .unwrap();
        let bmp = bmp.into_inner();
        let data = UploadData::Bitmap(Bitmap::new(bmp.clone()).unwrap());
        assert_eq!(data.known_size(), None);
        let size = data.open().await.unwrap().size();
        assert!(size < bmp.len() as u64);
        assert_eq!(data.known_size(), Some(size));
        let fit = Fit {
            width: 8,
            height: 8,
        };
        assert_eq!(data.preview(fit).unwrap().width(), 8);

        assert_eq!(Bitmap::new(vec![1, 2, 3]).unwrap_err(), [1, 2, 3]);
        let cut = UploadData::Bitmap(Bitmap::new(bmp[..bmp.len() / 2].to_vec()).unwrap());
        assert!(matches!(
            cut.open().await,
            Err(UploadFailure::Upload(UploadError::File))
        ));
    }

    /// A photo leaves its comment behind, from the disk and from memory;
    /// another file goes up as it is.
    #[tokio::test]
    async fn a_photo_goes_up_without_its_data() {
        let photo = b"\xFF\xD8\xFF\xFE\0\x07PLACE\xFF\xD9".to_vec();
        let other = b"PLACE".to_vec();
        for (n, (file, sent)) in [
            (photo, vec![0xFF, 0xD8, 0xFF, 0xD9]),
            (other.clone(), other),
        ]
        .into_iter()
        .enumerate()
        {
            let path = std::env::temp_dir().join(format!("oc-photo-{}-{n}", std::process::id()));
            std::fs::write(&path, &file).unwrap();
            for data in [
                UploadData::Path(path.clone()),
                UploadData::Bytes(file.into()),
            ] {
                let mut body = data.open().await.unwrap();
                assert_eq!(body.size(), sent.len() as u64);
                assert_eq!(body.piece().await.unwrap(), Some(sent.clone()));
            }
            std::fs::remove_file(&path).unwrap();
        }
    }

    #[test]
    fn a_preview_fits_its_box_and_has_a_size_limit() {
        let fit = Fit {
            width: 8,
            height: 8,
        };
        let png = crate::images::encode_png(32, 16, &[255; 32 * 16 * 4]).unwrap();
        let path = std::env::temp_dir().join(format!("oc-preview-{}.png", std::process::id()));
        std::fs::write(&path, &png).unwrap();
        for data in [
            UploadData::Path(path.clone()),
            UploadData::Bytes(png.clone().into()),
        ] {
            let image = data.preview(fit).unwrap();
            assert_eq!((image.width(), image.height()), (8, 4));
        }
        let mut large = png;
        large.resize(15 * 1024 * 1024 + 1, 0);
        std::fs::write(&path, &large).unwrap();
        assert!(UploadData::Path(path.clone()).preview(fit).is_none());
        assert!(UploadData::Bytes(large.into()).preview(fit).is_none());
        std::fs::remove_file(&path).unwrap();
        assert!(UploadData::Path(path).preview(fit).is_none());
        assert!(has_preview("a.PNG") && !has_preview("a.svg") && !has_preview("png"));
    }

    #[test]
    fn a_path_gives_its_base_name_and_stays_out_of_debug() {
        let f = UploadFile::at(PathBuf::from("/home/secret/a.png")).unwrap();
        assert_eq!(f.name, "a.png");
        assert!(!format!("{f:?}").contains("secret"));
        assert!(UploadFile::at(PathBuf::from("/")).is_none());
        let f = UploadFile::at(PathBuf::from("a\nb.png")).unwrap();
        assert_eq!(f.name, "a_b.png");
    }
}
