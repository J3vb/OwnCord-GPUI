//! A picture's right-click menu, in a message and in the viewer: Copy Image
//! (where the clipboard takes images, G-455), Copy Link and Open Link for a
//! picture from another site, Save Image. Ported from the current client
//! (J3vb/OwnCord, `Client/src/features/messaging/message-list/imageMenu.ts`).

use std::sync::Arc;
use std::time::Duration;

use gpui::{App, AppContext as _, ClipboardItem, Image, ImageFormat, RenderImage};
use owncord_client::images::{ImageState, encode_png};
use owncord_client::types::SessionId;
use owncord_ui::kit::MenuItem;
use owncord_ui::{Key, Text, Toast, ToastKind};

use super::viewer::{CopyAction, IMAGE_CLIPBOARD, Item, Target, copy_action};

/// The largest side of a copied picture whose size is not known.
const COPY_SIDE: u32 = 4096;
/// How often, and how many times, Copy looks whether the picture is there.
const COPY_EVERY: Duration = Duration::from_millis(50);
const COPY_TRIES: u32 = 600;

/// The menu of `item`.
pub(super) fn items(session: SessionId, item: &Item) -> Vec<MenuItem> {
    entries(IMAGE_CLIPBOARD, session, item)
}

fn entries(images: bool, session: SessionId, item: &Item) -> Vec<MenuItem> {
    let mut out = Vec::new();
    if copy_action(images, &item.target) == Some(CopyAction::Image) {
        let item = item.clone();
        out.push(MenuItem::new(Text::new(Key::PictureCopy), move |_, cx| {
            copy(session, &item, cx)
        }));
    }
    if let Target::External(url) = &item.target {
        let (copied, opened) = (Arc::clone(url), Arc::clone(url));
        out.push(MenuItem::new(
            Text::new(Key::PictureCopyLink),
            move |_, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(copied.to_string()));
                say(ToastKind::Success, Key::PictureLinkCopied, cx);
            },
        ));
        out.push(MenuItem::new(
            Text::new(Key::PictureOpenLink),
            move |_, cx| cx.open_url(&opened),
        ));
    }
    let item = item.clone();
    out.push(MenuItem::new(Text::new(Key::PictureSave), move |_, cx| {
        item.save(session, cx)
    }));
    out
}

/// Copies the whole picture as a PNG once it is decoded at its own size;
/// when that fails, as large as the message shows it.
pub(super) fn copy(session: SessionId, item: &Item, cx: &mut App) {
    let item = item.clone();
    let whole = (item.attachment.as_ref())
        .and_then(|a| a.width.zip(a.height))
        .filter(|&(w, h)| w > 0 && h > 0)
        .unwrap_or((COPY_SIDE, COPY_SIDE));
    let timer = cx.background_executor().clone();
    cx.spawn(async move |cx| {
        let mut image = None;
        for _ in 0..COPY_TRIES {
            match cx.update(|cx| item.state(session, whole, cx)) {
                ImageState::Loading => timer.timer(COPY_EVERY).await,
                ImageState::Ready(i) => {
                    image = Some(i);
                    break;
                }
                ImageState::Failed(_) => break,
            }
        }
        let image = image.or_else(|| match cx.update(|cx| item.small_state(session, cx)) {
            ImageState::Ready(i) => Some(i),
            _ => None,
        });
        let png = match image.as_deref().and_then(pixels) {
            Some((w, h, bgra)) => {
                cx.background_spawn(async move { encode_png(w, h, &bgra) })
                    .await
            }
            None => None,
        };
        cx.update(|cx| {
            let Some(png) = png else {
                return say(ToastKind::Error, Key::PictureCopyFailed, cx);
            };
            let image = Image::from_bytes(ImageFormat::Png, png);
            cx.write_to_clipboard(ClipboardItem::new_image(&image));
            say(ToastKind::Success, Key::PictureCopied, cx);
        });
    })
    .detach();
}

pub(super) fn say(kind: ToastKind, what: Key, cx: &mut App) {
    Toast::new(kind, Text::new(what)).show(cx);
}

fn pixels(image: &RenderImage) -> Option<(u32, u32, Vec<u8>)> {
    let size = image.size(0);
    Some((
        u32::try_from(size.width.0).ok()?,
        u32::try_from(size.height.0).ok()?,
        image.as_bytes(0)?.to_vec(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_menu_offers_what_the_picture_has() {
        let session = SessionId::new(1).unwrap();
        let item = |target| Item {
            target,
            attachment: None,
            small: (1, 1),
            preview: false,
        };
        let labels = |images, target| -> Vec<String> {
            let list = entries(images, session, &item(target));
            list.iter().map(|m| m.label().to_owned()).collect()
        };
        let own = Target::Attachment("a1".into());
        let linked = Target::External("https://i.example.net/cat.png".into());
        assert_eq!(labels(true, own.clone()), ["Copy image", "Save image"]);
        assert_eq!(labels(false, own), ["Save image"]);
        assert_eq!(
            labels(true, linked),
            ["Copy image", "Copy link", "Open link", "Save image"]
        );
    }
}
