//! What a view of a participant's camera got: how many pictures, their size
//! and whether they are pictures of something.

use std::sync::{Arc, Mutex, PoisonError};

use owncord_proto::{SessionId, UserId};
use owncord_voice_api::{Picture, PictureSize, VideoKind, VideoSource, VideoView, VideoViews};
use serde_json::{Value, json};
use tokio::task::JoinHandle;

/// The size of the tile the pictures are drawn in.
const TILE: PictureSize = PictureSize {
    width: 320,
    height: 180,
};

#[derive(Debug, Default)]
struct Seen {
    count: u64,
    size: Option<PictureSize>,
    /// How many different shades of green the last picture has: a black or
    /// one-colour picture has one or two.
    shades: usize,
}

/// A view that takes every picture, as a tile on the screen does.
#[derive(Debug)]
pub struct Watched {
    view: Arc<VideoView>,
    seen: Arc<Mutex<Seen>>,
    task: JoinHandle<()>,
}

impl Watched {
    /// Watches the camera of `user` until dropped.
    pub fn camera(views: &VideoViews, session: SessionId, user: UserId) -> Self {
        let source = VideoSource {
            user,
            kind: VideoKind::Camera,
        };
        let view = Arc::new(views.open(session, source));
        view.show(Some(TILE));
        let seen = Arc::<Mutex<Seen>>::default();
        let task = tokio::spawn({
            let (view, seen) = (view.clone(), seen.clone());
            async move {
                loop {
                    view.changed().await;
                    if let Some(picture) = view.take() {
                        let mut seen = seen.lock().unwrap_or_else(PoisonError::into_inner);
                        seen.count += 1;
                        seen.size = Some(picture.size);
                        seen.shades = shades(&picture);
                    }
                }
            }
        });
        Self { view, seen, task }
    }

    /// The state of the view and what it got so far.
    pub fn report(&self) -> Value {
        let seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
        json!({
            "state": format!("{:?}", self.view.state()),
            "count": seen.count,
            "width": seen.size.map(|s| s.width),
            "height": seen.size.map(|s| s.height),
            "shades": seen.shades,
        })
    }
}

impl Drop for Watched {
    fn drop(&mut self) {
        self.task.abort();
    }
}

fn shades(picture: &Picture) -> usize {
    let (pixels, _) = picture.bgra.as_chunks::<4>();
    let mut found = [false; 256];
    for [_, green, _, _] in pixels {
        found[usize::from(*green)] = true;
    }
    found.into_iter().filter(|f| *f).count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plain_picture_has_one_shade() {
        let size = PictureSize {
            width: 2,
            height: 1,
        };
        let plain = Picture {
            size,
            bgra: vec![0; 8],
        };
        assert_eq!(shades(&plain), 1);
        let two = Picture {
            size,
            bgra: vec![0, 1, 0, 255, 0, 2, 0, 255],
        };
        assert_eq!(shades(&two), 2);
    }
}
