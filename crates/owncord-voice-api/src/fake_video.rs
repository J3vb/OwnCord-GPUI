//! `FakePictures`: moving test pictures in place of the engine's, for UI
//! tests and screenshots.

use owncord_proto::SessionId;

use crate::video::{Arrived, Picture, PictureSize, VideoFeed, VideoSource, VideoStage, VideoViews};

/// Test pictures for the views of a channel.
#[derive(Debug)]
pub struct FakePictures {
    stage: VideoStage,
    feeds: Vec<(VideoFeed, PictureSize, u8)>,
    scan: Option<(VideoFeed, Picture)>,
    number: u64,
    mirrored: usize,
}

impl FakePictures {
    /// Pictures for whoever opens `views`.
    pub fn new(views: &VideoViews) -> Self {
        Self {
            stage: views.stage(),
            feeds: Vec::new(),
            scan: None,
            number: 0,
            mirrored: 0,
        }
    }

    /// The engine's end of the views.
    pub fn stage(&self) -> &VideoStage {
        &self.stage
    }

    /// Sends `source` in the call of `session`, `size` large, in a color
    /// picked by `hue`.
    pub fn add(&mut self, session: SessionId, source: VideoSource, size: PictureSize, hue: u8) {
        self.feeds
            .push((self.stage.feed(session, source), size, hue));
    }

    /// The preview's camera takes pictures of this size.
    pub fn add_preview(&mut self, size: PictureSize, hue: u8) {
        self.feeds.push((self.stage.preview(), size, hue));
    }

    /// The camera that looks for a code sees `picture` from now on.
    pub fn scan(&mut self, picture: Picture) {
        self.scan = Some((self.stage.scan(), picture));
    }

    /// Ends all pictures.
    pub fn end(&mut self) {
        self.feeds.clear();
        self.scan = None;
    }

    /// The next frame of every source, to the views that are ready for one.
    /// Returns how many got it.
    pub fn step(&mut self) -> usize {
        self.number += 1;
        let mut count = 0;
        self.mirrored = 0;
        for (feed, sent, hue) in &self.feeds {
            feed.arrived(Arrived {
                number: self.number,
                size: *sent,
            });
            for draw in feed.ready(self.number) {
                self.mirrored += usize::from(draw.mirrored);
                feed.deliver(
                    draw,
                    self.number,
                    painted(fit(*sent, draw.size), *hue, self.number),
                );
                count += 1;
            }
        }
        if let Some((feed, picture)) = &self.scan {
            feed.arrived(Arrived {
                number: self.number,
                size: picture.size,
            });
            for draw in feed.ready(self.number) {
                feed.deliver(draw, self.number, picture.clone());
                count += 1;
            }
        }
        count
    }

    /// How many views got the last frame as in a mirror.
    pub fn mirrored(&self) -> usize {
        self.mirrored
    }
}

/// `sent` made to fit in `space`, never larger.
fn fit(sent: PictureSize, space: PictureSize) -> PictureSize {
    let (w, h) = (u64::from(sent.width), u64::from(sent.height));
    let (sw, sh) = (u64::from(space.width), u64::from(space.height));
    let (width, height) = if w <= sw && h <= sh {
        (w, h)
    } else if w * sh >= h * sw {
        (sw, h * sw / w)
    } else {
        (w * sh / h, sh)
    };
    let side = |n: u64| u32::try_from(n.max(1)).unwrap_or(1);
    PictureSize {
        width: side(width),
        height: side(height),
    }
}

/// A gradient with a bright band that moves with `number`.
fn painted(size: PictureSize, hue: u8, number: u64) -> Picture {
    let (w, h) = (size.width.max(1), size.height.max(1));
    let band = u32::try_from(number * 7 % u64::from(w)).unwrap_or(0);
    let row = w as usize * 4;
    let mut bgra = Vec::with_capacity(row * h as usize);
    let mut above = None;
    for y in 0..h {
        let down = u8::try_from(y * 110 / h).unwrap_or(0);
        // Most rows are the one above again: pixel by pixel, debug code would
        // spend more time here than on all the rest of a call's tests.
        if above.replace(down) == Some(down) {
            bgra.extend_from_within(bgra.len() - row..);
            continue;
        }
        for x in 0..w {
            let across = u8::try_from(x * 90 / w).unwrap_or(0);
            let light = if x.abs_diff(band) < w / 40 + 1 { 40 } else { 0 };
            let base = 40 + across / 2 + down / 2 + light;
            bgra.extend_from_slice(&[
                base.wrapping_add(hue / 3),
                base.saturating_add(down / 2),
                base.saturating_add((255 - hue) / 4),
                255,
            ]);
        }
    }
    Picture { size, bgra }
}
