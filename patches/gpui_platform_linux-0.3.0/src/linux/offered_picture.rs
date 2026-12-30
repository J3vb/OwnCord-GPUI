// Modified for OwnCord-GPUI (see patches/README.md): a file of ours.
//! Pictures on the clipboard: one another program offers is read beside the UI
//! thread, and one that is copied here is found in the item.

use std::time::Duration;

use futures::channel::oneshot;
use gpui::{
    BackgroundExecutor, ClipboardEntry, ClipboardItem, Image, ImageFormat, OfferedImage, hash,
};

/// How long the other program may take before its answer and between two pieces.
/// The window does not wait for it, and a large picture can take seconds to make.
pub(crate) const PICTURE_PATIENCE: Duration = Duration::from_secs(10);

/// The largest picture that is read, in bytes: a screenshot of two 8K screens
/// without any compression.
pub(crate) const PICTURE_LIMIT: usize = 256 * 1024 * 1024;

/// Waits for the other program as long as the picture is wanted.
type ReadPicture = Box<dyn FnOnce(&dyn Fn() -> bool) -> anyhow::Result<Vec<u8>> + Send>;

/// The picture a copied item holds.
pub(crate) fn copied_picture(item: &ClipboardItem) -> Option<&Image> {
    item.entries().iter().find_map(|entry| match entry {
        ClipboardEntry::Image(image) => Some(image),
        _ => None,
    })
}

pub(crate) struct OfferedPicture {
    pub(crate) format: ImageFormat,
    pub(crate) read: ReadPicture,
}

impl OfferedPicture {
    /// Reads on a thread of its own: a program that does not answer would hold
    /// one of the few threads the executor has. The thread ends soon after the
    /// task that is returned is dropped.
    pub(crate) fn start(self, executor: &BackgroundExecutor) -> Option<OfferedImage> {
        let Self { format, read } = self;
        let (sender, receiver) = oneshot::channel();
        std::thread::Builder::new()
            .name("Clipboard picture".to_owned())
            .spawn(move || {
                let wanted = || !sender.is_canceled();
                if !wanted() {
                    return;
                }
                let bytes = read(&wanted).unwrap_or_else(|err| {
                    if wanted() {
                        log::error!("error reading a clipboard picture: {err:?}");
                    }
                    Vec::new()
                });
                let image = (!bytes.is_empty()).then(|| Image {
                    format,
                    id: hash(&bytes),
                    bytes,
                });
                sender.send(image).ok();
            })
            .inspect_err(|err| log::error!("no thread to read a clipboard picture: {err}"))
            .ok()?;
        Some(OfferedImage {
            format,
            image: executor.spawn(async move { receiver.await.ok().flatten() }),
        })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, mpsc};

    use super::*;
    use crate::linux::{LinuxDispatcher, PriorityQueueCalloopReceiver};

    #[test]
    fn the_reading_ends_when_its_task_is_dropped() {
        let (sender, _receiver) = PriorityQueueCalloopReceiver::new();
        let executor = BackgroundExecutor::new(Arc::new(LinuxDispatcher::new(sender)));
        let (ended, has_ended) = mpsc::channel();
        let picture = OfferedPicture {
            format: ImageFormat::Png,
            read: Box::new(move |wanted| {
                ended.send(false).ok();
                while wanted() {
                    std::thread::sleep(Duration::from_millis(1));
                }
                ended.send(true).ok();
                anyhow::bail!("not wanted")
            }),
        };
        let offered = picture.start(&executor).unwrap();
        let next = || has_ended.recv_timeout(Duration::from_secs(10));
        assert_eq!(next(), Ok(false), "it is read");
        drop(offered);
        assert_eq!(next(), Ok(true));
    }
}
