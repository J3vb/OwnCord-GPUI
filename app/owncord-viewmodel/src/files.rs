//! File cards (UI-19): what kind of file an attachment is, for its icon,
//! and its size as the card shows it.

use owncord_client::types::Attachment;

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
    let mime = if mime == "application/octet-stream" {
        String::new()
    } else {
        mime
    };
    let ext = a
        .filename
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    let ext = ext.as_str();
    if mime.starts_with("audio/") || (mime.is_empty() && AUDIO.contains(&ext)) {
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

/// A size as the current client shows it: `512 B`, `1.1 KB`, `212.4 MB`
/// (powers of 1024, one decimal).
pub fn size_text(bytes: u64) -> String {
    const K: u64 = 1024;
    #[allow(clippy::cast_precision_loss)]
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
    fn sizes_read_like_the_current_client() {
        assert_eq!(size_text(512), "512 B");
        assert_eq!(size_text(1126), "1.1 KB");
        assert_eq!(size_text(1_153_434), "1.1 MB");
        assert_eq!(size_text(222_717_542), "212.4 MB");
        assert_eq!(size_text(5 * 1024 * 1024 * 1024), "5120.0 MB");
    }
}
