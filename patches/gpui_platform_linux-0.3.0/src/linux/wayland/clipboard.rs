// Modified for OwnCord-GPUI (see patches/README.md): `read` reads files copied in a
// file manager, or text; a picture is read beside the UI thread (`offered_picture`).
// A copied picture is offered to other programs (`offered_types`, `contents_as`).

use std::{
    fs::File,
    io::{ErrorKind, Write},
    os::fd::{AsRawFd, BorrowedFd, OwnedFd},
};

use calloop::{LoopHandle, PostAction};
use filedescriptor::{FileDescriptor, Pipe};
use strum::IntoEnumIterator;
use wayland_client::{Connection, protocol::wl_data_offer::WlDataOffer};
use wayland_protocols::wp::primary_selection::zv1::client::zwp_primary_selection_offer_v1::ZwpPrimarySelectionOfferV1;

use crate::linux::{
    OfferedPicture, PICTURE_LIMIT, PICTURE_PATIENCE, copied_picture,
    platform::{
        COPIED_FILES_MIME_TYPES, PIPE_READ_TIMEOUT, copied_files, read_fd_while,
        read_fd_with_timeout,
    },
};
use gpui::{ClipboardItem, ImageFormat};

/// Text mime types that we'll offer to other programs.
pub(crate) const TEXT_MIME_TYPES: [&str; 3] =
    ["text/plain;charset=utf-8", "UTF8_STRING", "text/plain"];
pub(crate) const FILE_LIST_MIME_TYPE: &str = "text/uri-list";

/// Text mime types that we'll accept from other programs.
pub(crate) const ALLOWED_TEXT_MIME_TYPES: [&str; 2] = ["text/plain;charset=utf-8", "UTF8_STRING"];

/// The types `item` is offered in: those of text, and that of its picture.
pub(crate) fn offered_types(item: &ClipboardItem) -> Vec<&'static str> {
    let picture = copied_picture(item).map(|image| image.format.mime_type());
    let mut types = Vec::new();
    if picture.is_none() || item.text().is_some() {
        types.extend(TEXT_MIME_TYPES);
    }
    types.extend(picture);
    types
}

/// What `item` hands to a program that asks for `mime_type`.
fn contents_as(item: &ClipboardItem, mime_type: &str) -> Option<Vec<u8>> {
    match copied_picture(item) {
        Some(image) if image.format.mime_type() == mime_type => Some(image.bytes.clone()),
        _ => item.text().map(String::into_bytes),
    }
}

pub(crate) struct Clipboard {
    connection: Connection,
    loop_handle: LoopHandle<'static, ()>,
    self_mime: String,

    // Internal clipboard
    contents: Option<ClipboardItem>,
    primary_contents: Option<ClipboardItem>,

    // External clipboard
    cached_read: Option<ClipboardItem>,
    current_offer: Option<DataOffer<WlDataOffer>>,
    cached_primary_read: Option<ClipboardItem>,
    current_primary_offer: Option<DataOffer<ZwpPrimarySelectionOfferV1>>,
}

pub(crate) trait ReceiveData {
    fn receive_data(&self, mime_type: String, fd: BorrowedFd<'_>);
}

impl ReceiveData for WlDataOffer {
    fn receive_data(&self, mime_type: String, fd: BorrowedFd<'_>) {
        self.receive(mime_type, fd);
    }
}

impl ReceiveData for ZwpPrimarySelectionOfferV1 {
    fn receive_data(&self, mime_type: String, fd: BorrowedFd<'_>) {
        self.receive(mime_type, fd);
    }
}

#[derive(Clone, Debug)]
/// Wrapper for `WlDataOffer` and `ZwpPrimarySelectionOfferV1`, used to help track mime types.
pub(crate) struct DataOffer<T: ReceiveData> {
    pub inner: T,
    mime_types: Vec<String>,
}

impl<T: ReceiveData> DataOffer<T> {
    pub fn new(offer: T) -> Self {
        Self {
            inner: offer,
            mime_types: Vec::new(),
        }
    }

    pub fn add_mime_type(&mut self, mime_type: String) {
        self.mime_types.push(mime_type)
    }

    fn has_mime_type(&self, mime_type: &str) -> bool {
        self.mime_types.iter().any(|t| t == mime_type)
    }

    /// Asks for the contents; they come through the pipe that is returned.
    fn request(&self, connection: &Connection, mime_type: &str) -> gpui::Result<FileDescriptor> {
        let pipe = Pipe::new()?;
        self.inner.receive_data(mime_type.to_string(), unsafe {
            BorrowedFd::borrow_raw(pipe.write.as_raw_fd())
        });
        drop(pipe.write);
        connection.flush()?;
        Ok(pipe.read)
    }

    fn read_bytes(&self, connection: &Connection, mime_type: &str) -> Option<Vec<u8>> {
        let read = self
            .request(connection, mime_type)
            .and_then(|fd| read_fd_with_timeout(fd, PIPE_READ_TIMEOUT));
        match read {
            Ok(bytes) => Some(bytes),
            Err(err) => {
                log::error!("error reading clipboard pipe: {err:?}");
                None
            }
        }
    }

    fn read_files(&self, connection: &Connection) -> Option<ClipboardItem> {
        let mime_type = COPIED_FILES_MIME_TYPES
            .into_iter()
            .find(|mime_type| self.has_mime_type(mime_type))?;
        copied_files(&self.read_bytes(connection, mime_type)?)
    }

    fn read_text(&self, connection: &Connection) -> Option<ClipboardItem> {
        let mime_type = self.mime_types.iter().find(|&mime_type| {
            ALLOWED_TEXT_MIME_TYPES
                .iter()
                .any(|&allowed| allowed == mime_type)
        })?;
        let bytes = self.read_bytes(connection, mime_type)?;
        let text_content = match String::from_utf8(bytes) {
            Ok(content) => content,
            Err(e) => {
                log::error!("Failed to convert clipboard content to UTF-8: {}", e);
                return None;
            }
        };

        // Normalize the text to unix line endings, otherwise
        // copying from eg: firefox inserts a lot of blank
        // lines, and that is super annoying.
        let result = text_content.replace("\r\n", "\n");
        Some(ClipboardItem::new_string(result))
    }

    fn offered_picture(&self, connection: &Connection) -> Option<OfferedPicture> {
        let format = ImageFormat::iter().find(|f| self.has_mime_type(f.mime_type()))?;
        let fd = self
            .request(connection, format.mime_type())
            .inspect_err(|err| log::error!("error asking for a clipboard picture: {err:?}"))
            .ok()?;
        Some(OfferedPicture {
            format,
            read: Box::new(move |wanted| {
                read_fd_while(fd, PICTURE_PATIENCE, PICTURE_LIMIT, wanted)
            }),
        })
    }
}

impl Clipboard {
    pub fn new(connection: Connection, loop_handle: LoopHandle<'static, ()>) -> Self {
        Self {
            connection,
            loop_handle,
            self_mime: format!("pid/{}", std::process::id()),

            contents: None,
            primary_contents: None,

            cached_read: None,
            current_offer: None,
            cached_primary_read: None,
            current_primary_offer: None,
        }
    }

    pub fn set(&mut self, item: ClipboardItem) {
        self.contents = Some(item);
    }

    pub fn set_primary(&mut self, item: ClipboardItem) {
        self.primary_contents = Some(item);
    }

    pub fn set_offer(&mut self, data_offer: Option<DataOffer<WlDataOffer>>) {
        self.cached_read = None;
        self.current_offer = data_offer;
    }

    pub fn set_primary_offer(&mut self, data_offer: Option<DataOffer<ZwpPrimarySelectionOfferV1>>) {
        self.cached_primary_read = None;
        self.current_primary_offer = data_offer;
    }

    pub fn self_mime(&self) -> String {
        self.self_mime.clone()
    }

    pub fn send(&self, mime_type: String, fd: OwnedFd) {
        if let Some(bytes) = self
            .contents
            .as_ref()
            .and_then(|contents| contents_as(contents, &mime_type))
        {
            self.send_bytes(fd, bytes);
        }
    }

    pub fn send_primary(&self, _mime_type: String, fd: OwnedFd) {
        if let Some(text) = self
            .primary_contents
            .as_ref()
            .and_then(|contents| contents.text())
        {
            self.send_bytes(fd, text.as_bytes().to_owned());
        }
    }

    pub fn read(&mut self) -> Option<ClipboardItem> {
        let offer = self.current_offer.as_ref()?;
        if let Some(cached) = self.cached_read.clone() {
            return Some(cached);
        }

        if offer.has_mime_type(&self.self_mime) {
            return self.contents.clone();
        }

        let item = offer
            .read_files(&self.connection)
            .or_else(|| offer.read_text(&self.connection))?;

        self.cached_read = Some(item.clone());
        Some(item)
    }

    pub fn read_primary(&mut self) -> Option<ClipboardItem> {
        let offer = self.current_primary_offer.as_ref()?;
        if let Some(cached) = self.cached_primary_read.clone() {
            return Some(cached);
        }

        if offer.has_mime_type(&self.self_mime) {
            return self.primary_contents.clone();
        }

        let item = offer.read_text(&self.connection)?;

        self.cached_primary_read = Some(item.clone());
        Some(item)
    }

    /// The picture another program offers.
    pub fn offered_picture(&self) -> Option<OfferedPicture> {
        let offer = self.current_offer.as_ref()?;
        if offer.has_mime_type(&self.self_mime) {
            return None;
        }
        offer.offered_picture(&self.connection)
    }

    pub fn send_bytes(&self, fd: OwnedFd, bytes: Vec<u8>) {
        // A program that reads slowly must not hold the window.
        unblock(&fd);
        let mut written = 0;
        self.loop_handle
            .insert_source(
                calloop::generic::Generic::new(
                    File::from(fd),
                    calloop::Interest::WRITE,
                    calloop::Mode::Level,
                ),
                move |_, file, _| {
                    let file = unsafe { file.get_mut() };
                    loop {
                        match file.write(&bytes[written..]) {
                            Ok(n) if written + n == bytes.len() => {
                                written += n;
                                break Ok(PostAction::Remove);
                            }
                            Ok(n) => written += n,
                            Err(err) if err.kind() == ErrorKind::WouldBlock => {
                                break Ok(PostAction::Continue);
                            }
                            Err(_) => break Ok(PostAction::Remove),
                        }
                    }
                },
            )
            .unwrap();
    }
}

fn unblock(fd: &OwnedFd) {
    // SAFETY: `fd` is open for as long as it is borrowed here.
    unsafe {
        let flags = libc::fcntl(fd.as_raw_fd(), libc::F_GETFL);
        if flags == -1 || libc::fcntl(fd.as_raw_fd(), libc::F_SETFL, flags | libc::O_NONBLOCK) == -1
        {
            log::warn!("a clipboard pipe stays blocking");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_copied_picture_is_offered_as_a_picture_and_text_as_text() {
        let image = gpui::Image::from_bytes(ImageFormat::Png, b"a picture".to_vec());
        let picture = ClipboardItem::new_image(&image);
        assert_eq!(offered_types(&picture), ["image/png"]);
        assert_eq!(
            contents_as(&picture, "image/png").as_deref(),
            Some(&b"a picture"[..])
        );
        assert_eq!(contents_as(&picture, "UTF8_STRING"), None);

        let text = ClipboardItem::new_string("a text".into());
        assert_eq!(offered_types(&text), TEXT_MIME_TYPES);
        assert_eq!(
            contents_as(&text, "UTF8_STRING").as_deref(),
            Some(&b"a text"[..])
        );
    }
}
