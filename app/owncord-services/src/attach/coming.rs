//! A picture another program is still handing over takes its place in the draft
//! at once (D-588).

use gpui::{App, Image, ImageFormat, OfferedImage};
use owncord_client::uploads::{Coming, UploadData, UploadFile};

use super::picture_file;

/// The file of a picture that is on its way: a message sent meanwhile waits for
/// it, as for any upload. One that never comes is a file that cannot be read,
/// and one whose file is dropped is not read on.
pub fn coming_file(offered: OfferedImage, cx: &App) -> UploadFile {
    let OfferedImage { format, image } = offered;
    let name = match format {
        // It goes up as a PNG.
        ImageFormat::Bmp => "image.png".to_owned(),
        format => {
            let picture = Image {
                format,
                ..Image::empty()
            };
            picture_file(picture).name
        }
    };
    let (arrival, coming) = Coming::new();
    cx.background_executor()
        .spawn(arrival.bring_from(async move { Some(picture_file(image.await?).data) }))
        .detach();
    UploadFile {
        name,
        data: UploadData::Coming(coming),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use gpui::TestAppContext;

    use super::*;

    /// A tile that is removed, or that the draft had no room for, ends the
    /// reading: holding Ctrl+V does not pile it up.
    #[gpui::test]
    fn a_picture_is_read_as_long_as_its_file_is_there(cx: &mut TestAppContext) {
        let reading = Arc::new(());
        let read = Arc::clone(&reading);
        let offered = OfferedImage {
            format: ImageFormat::Png,
            image: cx.executor().spawn(async move {
                let _read = read;
                std::future::pending().await
            }),
        };
        let file = cx.update(|cx| coming_file(offered, cx));
        cx.run_until_parked();
        assert_eq!(Arc::strong_count(&reading), 2);
        drop(file);
        cx.run_until_parked();
        assert_eq!(Arc::strong_count(&reading), 1);
    }
}
