//! Adding files to a draft of a message box, from a file picker, a drop or a
//! paste, and the words for a file that does not go. Behaviour and wording
//! follow the current client (J3vb/OwnCord,
//! `Client/src/features/messaging/composer/inputAttachments.ts`).

use std::path::PathBuf;
use std::sync::Arc;

use gpui::{App, ClipboardEntry, ClipboardItem, Image, ImageFormat};
use owncord_client::images::bmp_to_png;
use owncord_client::types::{UploadError, UploadPolicy};
use owncord_client::uploads::{
    AddRefusal, MAX_ATTACHMENTS, UploadData, UploadFailure, UploadFile, files_of_uri_list,
    plain_name,
};
use owncord_ui::{Key, Text};
use owncord_viewmodel::DraftKey;

use crate::uploads::UploadDesk;

/// Whole megabytes, as the current client counts them.
pub fn megabytes(bytes: u64) -> String {
    (bytes / (1024 * 1024)).to_string()
}

/// Why the file `name` has no upload, as a sentence.
pub fn failure_text(name: &str, why: &UploadFailure, policy: &UploadPolicy) -> Text {
    let named = |key| Text::new(key).arg("filename", plain_name(name).to_owned());
    let too_large = |max| named(Key::UploadTooLarge).arg("limit", megabytes(max));
    let detail =
        |key: Key| Text::new(Key::UploadFailedDetail).arg("detail", Text::new(key).resolve());
    match why {
        UploadFailure::TooLarge { max } => too_large(*max),
        UploadFailure::BlockedType { extension } if extension.is_empty() => {
            named(Key::UploadTypeNotAccepted)
        }
        UploadFailure::BlockedType { extension } => {
            named(Key::UploadTypeBlocked).arg("ext", extension.clone())
        }
        UploadFailure::Cancelled => Text::new(Key::UploadCancelled),
        UploadFailure::NotAttached => Text::new(Key::UploadNotAttached),
        UploadFailure::Upload(e) => match e {
            UploadError::TooLarge => too_large(policy.max_upload_bytes),
            UploadError::BlockedType => named(Key::UploadTypeNotAccepted),
            UploadError::QuotaFull => detail(Key::UploadQuotaFull),
            UploadError::LowDisk => detail(Key::UploadLowDisk),
            UploadError::Storage => detail(Key::UploadNotStored),
            UploadError::TimedOut => detail(Key::UploadTimedOut),
            UploadError::ShuttingDown => detail(Key::UploadServerUnavailable),
            UploadError::Unauthorized => detail(Key::UploadSessionExpired),
            UploadError::Network => detail(Key::UploadNoConnection),
            UploadError::File => detail(Key::UploadUnreadable),
            UploadError::RateLimited { .. } | UploadError::Refused(_) => {
                Text::new(Key::UploadFailed)
            }
        },
    }
}

/// Too many files for one message.
pub fn too_many() -> Text {
    Text::new(Key::UploadTooMany).arg("max", MAX_ATTACHMENTS.to_string())
}

/// Takes `files` into the draft `at` as far as they fit. The notice of that
/// draft ([`crate::uploads::UploadBoard::notice`]) says why the rest was
/// left.
pub fn add_files(
    at: DraftKey,
    files: Vec<UploadFile>,
    policy: &UploadPolicy,
    can_attach: Option<bool>,
    cx: &mut App,
) {
    let Some(desk) = UploadDesk::get(cx) else {
        return;
    };
    if files.is_empty() {
        return;
    }
    desk.clear_notice(at, cx);
    for file in files {
        let why = match desk.actions.add(at, file, policy, can_attach) {
            Ok(_) => continue,
            Err(AddRefusal::NoSession) => return,
            Err(AddRefusal::Disabled) => Text::new(Key::AttachServerDisabled),
            Err(AddRefusal::NotAllowed) => Text::new(Key::AttachNotAllowed),
            Err(AddRefusal::TooMany) => too_many(),
        };
        return desk.refuse(at, why, cx);
    }
}

/// What a paste brings besides text.
#[derive(Debug, Clone)]
pub enum Pasted {
    /// Copied files.
    Files(Vec<PathBuf>),
    /// Text that names files, if they are here
    /// ([`owncord_client::uploads::are_files`]); else it is text.
    Addresses(Vec<PathBuf>, String),
    /// A picture; [`picture_file`] makes a file of it.
    Picture(Image),
}

/// The files or the picture of a paste; `None` when it is text. Text goes
/// before a picture: an office program offers a picture of the text it
/// copied.
pub fn pasted(item: &ClipboardItem) -> Option<Pasted> {
    let paths: Vec<PathBuf> = (item.entries().iter())
        .filter_map(|e| match e {
            ClipboardEntry::ExternalPaths(p) => Some(p.paths().to_vec()),
            _ => None,
        })
        .flatten()
        .collect();
    if !paths.is_empty() {
        return Some(Pasted::Files(paths));
    }
    if let Some(text) = item.text().filter(|t| !t.trim().is_empty()) {
        return files_of_uri_list(&text).map(|paths| Pasted::Addresses(paths, text));
    }
    item.entries().iter().find_map(|e| match e {
        ClipboardEntry::Image(i) => Some(Pasted::Picture(i.clone())),
        _ => None,
    })
}

/// A pasted picture as a file. A bitmap (a Windows screen capture) becomes a
/// PNG first, which others can see inline; call it off the UI thread.
pub fn picture_file(image: Image) -> UploadFile {
    let ext = match image.format {
        ImageFormat::Png => "png",
        ImageFormat::Jpeg => "jpg",
        ImageFormat::Webp => "webp",
        ImageFormat::Gif => "gif",
        ImageFormat::Svg => "svg",
        ImageFormat::Bmp => "bmp",
        ImageFormat::Tiff => "tiff",
        ImageFormat::Ico => "ico",
        ImageFormat::Pnm => "pnm",
    };
    let png = (ext == "bmp").then(|| bmp_to_png(&image.bytes)).flatten();
    let ext = if png.is_some() { "png" } else { ext };
    UploadFile {
        name: format!("image.{ext}"),
        data: UploadData::Bytes(Arc::from(png.unwrap_or(image.bytes))),
    }
}
