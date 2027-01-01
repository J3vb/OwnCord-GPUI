// Modified for OwnCord-GPUI (see patches/README.md): this file is ours.
//! Pictures on the pasteboard.

use gpui::{Image, ImageFormat, OfferedImage, Task};
use objc2::AnyThread;
use objc2_foundation::{NSData, NSString};
use objc2_ui_kit::{UIImage, UIPasteboard};

/// The formats that are read and written as they are.
const KINDS: [(ImageFormat, &str); 4] = [
    (ImageFormat::Gif, "com.compuserve.gif"),
    (ImageFormat::Png, "public.png"),
    (ImageFormat::Jpeg, "public.jpeg"),
    (ImageFormat::Webp, "org.webmproject.webp"),
];

/// The picture on the pasteboard; one in another format, such as HEIC, comes
/// as a JPEG.
pub(super) fn read_image(pasteboard: &UIPasteboard) -> Option<OfferedImage> {
    // SAFETY: on the main thread. This one does not make iOS ask the user.
    if !unsafe { pasteboard.hasImages() } {
        return None;
    }
    let (format, data) = (KINDS.iter())
        .find_map(|(format, kind)| {
            let data = pasteboard.dataForPasteboardType(&NSString::from_str(kind))?;
            Some((*format, data))
        })
        .or_else(|| {
            // SAFETY: on the main thread.
            let image = unsafe { pasteboard.image() }?;
            Some((ImageFormat::Jpeg, image.jpeg_representation(0.9)?))
        })?;
    Some(OfferedImage {
        format,
        image: Task::ready(Some(Image::from_bytes(format, data.to_vec()))),
    })
}

/// Puts a picture on the pasteboard; `false` when iOS cannot read it.
pub(super) fn write_image(pasteboard: &UIPasteboard, image: &Image) -> bool {
    let data = NSData::with_bytes(&image.bytes);
    if let Some((_, kind)) = KINDS[..3]
        .iter()
        .find(|(format, _)| *format == image.format)
    {
        pasteboard.setData_forPasteboardType(&data, &NSString::from_str(kind));
        return true;
    }
    // Most apps take no other format, so iOS turns it into one they do.
    let Some(image) = UIImage::initWithData(UIImage::alloc(), &data) else {
        return false;
    };
    // SAFETY: on the main thread.
    unsafe { pasteboard.setImage(Some(&image)) };
    true
}
