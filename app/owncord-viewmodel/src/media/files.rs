//! File cards (UI-19): what kind of file an attachment is, for its icon,
//! whether its card shows its start, and its size as the card shows it.

use owncord_client::text_files::{FileType, file_type};
use owncord_client::types::Attachment;
use owncord_client::uploads::is_spoiler_name;

use crate::time::clock;

/// The kind of a file, from its MIME type or else its extension.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileKind {
    /// zip, 7z, tar and the like.
    Archive,
    /// PDF, text and office documents.
    Document,
    /// Sound.
    Audio,
    /// Video.
    Video,
    /// A picture the client does not show inline (SVG, HEIC, TIFF...).
    Image,
    /// Source code and data files.
    Code,
    /// Anything else.
    Other,
}

const ARCHIVES: [&str; 9] = ["zip", "7z", "rar", "tar", "gz", "tgz", "bz2", "xz", "zst"];
const DOCUMENTS: [&str; 12] = [
    "pdf", "txt", "md", "rtf", "doc", "docx", "odt", "xls", "xlsx", "ods", "ppt", "pptx",
];
const AUDIO: [&str; 8] = ["mp3", "ogg", "oga", "opus", "wav", "flac", "m4a", "aac"];
const VIDEO: [&str; 6] = ["mp4", "webm", "mov", "mkv", "avi", "m4v"];
const IMAGES: [&str; 9] = [
    "png", "jpg", "jpeg", "gif", "webp", "svg", "heic", "heif", "tiff",
];
const CODE: [&str; 16] = [
    "json", "js", "ts", "rs", "go", "py", "c", "h", "cpp", "cs", "java", "sh", "toml", "yaml",
    "yml", "xml",
];

/// What `a` holds when its card shows its start: a plain text file with a
/// known extension, not empty and not marked as a spoiler.
pub fn preview_type(a: &Attachment) -> Option<FileType> {
    let mime = a.mime_type.as_deref()?.split(';').next()?.trim();
    (a.size > 0 && mime.eq_ignore_ascii_case("text/plain") && !is_spoiler_name(&a.filename))
        .then(|| file_type(&a.filename))?
}

/// The kind of `a`.
pub fn kind(a: &Attachment) -> FileKind {
    let mime = a
        .mime_type
        .as_deref()
        .and_then(|m| m.split(';').next())
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    // "Some bytes" says nothing: the name decides.
    if mime == "application/octet-stream" {
        kind_of("", &a.filename)
    } else {
        kind_of(&mime, &a.filename)
    }
}

/// The kind of a local file named `name`.
pub fn kind_of_name(name: &str) -> FileKind {
    kind_of("", name)
}

fn kind_of(mime: &str, name: &str) -> FileKind {
    let ext = name
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    let ext = ext.as_str();
    if mime.starts_with("audio/") || mime == OGG || (mime.is_empty() && AUDIO.contains(&ext)) {
        FileKind::Audio
    } else if mime.starts_with("video/") || (mime.is_empty() && VIDEO.contains(&ext)) {
        FileKind::Video
    } else if mime.starts_with("image/") || IMAGES.contains(&ext) {
        FileKind::Image
    } else if ARCHIVES.contains(&ext) || mime.contains("zip") || mime.ends_with("x-tar") {
        FileKind::Archive
    } else if DOCUMENTS.contains(&ext) || mime == "application/pdf" || mime.starts_with("text/") {
        if CODE.contains(&ext) {
            FileKind::Code
        } else {
            FileKind::Document
        }
    } else if CODE.contains(&ext) || mime == "application/json" {
        FileKind::Code
    } else {
        FileKind::Other
    }
}

/// What a server finds in the bytes of every Ogg file, with sound or video.
const OGG: &str = "application/ogg";

/// The audio types that get a player row: MP3, Ogg (Vorbis or Opus), WAV and
/// WebM.
const INLINE_AUDIO: [&str; 9] = [
    OGG,
    "audio/mpeg",
    "audio/mp3",
    "audio/ogg",
    "audio/opus",
    "audio/wav",
    "audio/wave",
    "audio/x-wav",
    "audio/webm",
];

/// Whether `a` gets a player row (by its MIME type only).
pub fn plays_inline(a: &Attachment) -> bool {
    let mime = a
        .mime_type
        .as_deref()
        .and_then(|m| m.split(';').next())
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    INLINE_AUDIO.contains(&mime.as_str())
}

/// The video types that get a poster, as in the current client.
const INLINE_VIDEO: [&str; 7] = [
    "video/mp4",
    "video/webm",
    "video/ogg",
    "video/quicktime",
    "video/3gpp",
    "video/x-m4v",
    "video/x-matroska",
];

/// The extension of each [`INLINE_VIDEO`] type.
const MIME_EXTENSIONS: [&str; 7] = ["mp4", "webm", "ogv", "mov", "3gp", "m4v", "mkv"];

/// Video extensions trusted only when the server gave no real type.
const VIDEO_EXTENSIONS: [&str; 7] = ["mov", "mp4", "m4v", "webm", "mkv", "3gp", "ogv"];

/// The extension `a` is opened with in the system's player, when it shows
/// as a video poster: its own when that is a video extension, else the
/// one of its MIME type. A copy opened elsewhere always carries a video
/// extension, so the system picks a video player for it.
pub fn video_extension(a: &Attachment) -> Option<&'static str> {
    let mime = a
        .mime_type
        .as_deref()
        .and_then(|m| m.split(';').next())
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    let own = a
        .filename
        .rsplit_once('.')
        .filter(|(stem, _)| !stem.is_empty())
        .and_then(|(_, e)| {
            let e = e.to_ascii_lowercase();
            VIDEO_EXTENSIONS.iter().copied().find(|v| *v == e)
        });
    if let Some(at) = INLINE_VIDEO.iter().position(|m| *m == mime) {
        return Some(own.unwrap_or(MIME_EXTENSIONS[at]));
    }
    if !mime.is_empty() && mime != "application/octet-stream" {
        return None;
    }
    own
}

/// Whether `a` shows as a video poster: by its MIME type, or by its
/// extension when the type is missing or generic (as the current client).
pub fn is_video(a: &Attachment) -> bool {
    video_extension(a).is_some()
}

/// A clip time as the player shows it: `0:42`, `3:15`, `1:02:03`.
pub fn clip_time(d: std::time::Duration) -> String {
    clock(d.as_secs())
}

/// A size as the current client shows it: `512 B`, `1.1 KB`, `212.4 MB`
/// (powers of 1024, one decimal).
pub fn size_text(bytes: u64) -> String {
    const K: u64 = 1024;
    let tenths = |div: u64| (bytes as f64) / (div as f64);
    if bytes < K {
        format!("{bytes} B")
    } else if bytes < K * K {
        format!("{:.1} KB", tenths(K))
    } else {
        format!("{:.1} MB", tenths(K * K))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(name: &str, mime: Option<&str>) -> Attachment {
        Attachment {
            id: "a".into(),
            filename: name.into(),
            size: 1,
            mime_type: mime.map(Into::into),
            url: None,
            width: None,
            height: None,
            duration_ms: None,
            waveform: None,
        }
    }

    #[test]
    fn kinds_come_from_the_type_then_the_extension() {
        assert_eq!(kind(&file("b.zip", None)), FileKind::Archive);
        assert_eq!(
            kind(&file("b.bin", Some("application/zip"))),
            FileKind::Archive
        );
        assert_eq!(
            kind(&file("notes.pdf", Some("application/pdf"))),
            FileKind::Document
        );
        assert_eq!(
            kind(&file("take.ogg", Some("audio/ogg; codecs=opus"))),
            FileKind::Audio
        );
        assert_eq!(
            kind(&file("take.opus", Some("application/ogg"))),
            FileKind::Audio
        );
        assert_eq!(kind(&file("clip.mp4", None)), FileKind::Video);
        assert_eq!(kind(&file("x.svg", Some("image/svg+xml"))), FileKind::Image);
        assert_eq!(kind(&file("main.rs", Some("text/plain"))), FileKind::Code);
        assert_eq!(kind(&file("setup.exe", None)), FileKind::Other);
        assert_eq!(
            kind(&file("clip.mp4", Some("text/plain"))),
            FileKind::Document,
            "a type the server recorded wins over the name"
        );
        assert_eq!(
            kind(&file("clip.mp4", Some("application/octet-stream"))),
            FileKind::Video
        );
    }

    #[test]
    fn only_types_that_can_be_decoded_play_inline() {
        // As a server sends an uploaded one.
        assert!(plays_inline(&file("take.ogg", Some("application/ogg"))));
        assert!(plays_inline(&file("v.ogg", Some("audio/ogg; codecs=opus"))));
        assert!(plays_inline(&file("v.webm", Some("Audio/WebM"))));
        assert!(plays_inline(&file("s.mp3", Some("audio/mpeg"))));
        assert!(!plays_inline(&file("s.flac", Some("audio/flac"))));
        assert!(!plays_inline(&file("s.mp3", None)));
        assert!(!plays_inline(&file(
            "s.mp3",
            Some("application/octet-stream")
        )));
    }

    #[test]
    fn videos_by_type_or_by_name_when_untyped() {
        assert!(is_video(&file("a.mp4", Some("video/mp4"))));
        assert!(is_video(&file("a.MOV", None)));
        assert!(is_video(&file("a.mkv", Some("application/octet-stream"))));
        assert!(!is_video(&file("a.avi", Some("video/x-msvideo"))));
        assert!(!is_video(&file("a.mp4", Some("text/plain"))));
        assert!(!is_video(&file(".mp4", None)));
    }

    #[test]
    fn an_opened_video_always_has_a_video_extension() {
        assert_eq!(
            video_extension(&file("a.MKV", Some("video/mp4"))),
            Some("mkv")
        );
        assert_eq!(
            video_extension(&file("a.exe", Some("video/mp4"))),
            Some("mp4")
        );
        assert_eq!(
            video_extension(&file("clip", Some("video/quicktime"))),
            Some("mov")
        );
        assert_eq!(video_extension(&file("a.webm", None)), Some("webm"));
        assert_eq!(video_extension(&file("a.exe", None)), None);
    }

    #[test]
    fn clip_times_read_as_minutes_and_seconds() {
        use std::time::Duration;
        assert_eq!(clip_time(Duration::from_millis(42_900)), "0:42");
        assert_eq!(clip_time(Duration::from_secs(195)), "3:15");
        assert_eq!(clip_time(Duration::from_secs(3_723)), "1:02:03");
    }

    #[test]
    fn sizes_read_like_the_current_client() {
        assert_eq!(size_text(512), "512 B");
        assert_eq!(size_text(1126), "1.1 KB");
        assert_eq!(size_text(1_153_434), "1.1 MB");
        assert_eq!(size_text(222_717_542), "212.4 MB");
        assert_eq!(size_text(5 * 1024 * 1024 * 1024), "5120.0 MB");
    }
}
