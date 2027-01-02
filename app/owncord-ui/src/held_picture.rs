//! The newest picture of a camera or a shared screen, held by the view that
//! draws it. Each picture is a GPUI image of its own; the one before it is
//! released.

use std::cell::Cell;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{App, RenderImage, Window};
use owncord_client::images::picture_frame;
use owncord_client::types::Picture;

/// A new picture that is not drawn for this long is not on the screen: its
/// view asks for no more until it is drawn again. So whatever covers or
/// removes it, nothing is received, and no camera stays on, for a picture
/// nobody sees.
const UNSEEN: Duration = Duration::from_secs(1);

/// The picture.
#[derive(Default)]
pub struct HeldPicture {
    image: Option<Arc<RenderImage>>,
    /// Since when there is one that was not drawn.
    undrawn: Cell<Option<Instant>>,
}

impl HeldPicture {
    /// The picture, to draw.
    pub fn image(&self) -> Option<&Arc<RenderImage>> {
        self.image.as_ref()
    }

    /// `picture` came at `now`. Says whether it can be drawn.
    pub fn show(&mut self, picture: Picture, now: Instant, window: &mut Window) -> bool {
        let Some(frame) = picture_frame(picture) else {
            return false;
        };
        self.put(Some(Arc::new(RenderImage::new(vec![frame]))), window);
        self.undrawn.set(self.undrawn.get().or(Some(now)));
        true
    }

    /// The source stopped: no old picture stays. Says whether there was one.
    pub fn clear(&mut self, window: &mut Window) -> bool {
        let had = self.image.is_some();
        self.put(None, window);
        had
    }

    fn put(&mut self, image: Option<Arc<RenderImage>>, window: &mut Window) {
        if let Some(old) = std::mem::replace(&mut self.image, image) {
            // One that cannot be released is only memory.
            window.drop_image(old).ok();
        }
    }

    /// It is drawn.
    pub fn drawn(&self) {
        self.undrawn.set(None);
    }

    /// Whether its view is no longer on the screen at `now`.
    pub fn is_unseen(&self, now: Instant) -> bool {
        self.undrawn.get().is_some_and(|at| now - at > UNSEEN)
    }

    /// Lets go of it, with its view.
    pub fn release(&mut self, cx: &mut App) {
        if let Some(image) = self.image.take() {
            cx.drop_image(image, None);
        }
    }
}
