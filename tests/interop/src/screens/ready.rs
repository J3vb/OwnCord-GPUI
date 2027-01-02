//! The colours as H.264, as a graphics card's encoder gives them: in 1600x900
//! and 1280x720, each a keyframe and seven pictures that change nothing.
//! Made with ffmpeg (libx264, baseline profile, BT.709), without its notes.

use std::sync::PoisonError;
use std::time::Instant;

use owncord_voice::screen::{Encoded, Shape, Size};

use super::{Asked, fitted};

const HIGH: [&[u8]; 2] = [
    include_bytes!("900-green.h264"),
    include_bytes!("900-orange.h264"),
];
const LOW: [&[u8]; 2] = [
    include_bytes!("720-green.h264"),
    include_bytes!("720-orange.h264"),
];

const START: &[u8] = &[0, 0, 0, 1];

/// The pictures of a clip, each with its headers.
fn pictures(clip: &'static [u8]) -> Vec<&'static [u8]> {
    let starts: Vec<_> = clip
        .windows(START.len())
        .enumerate()
        .filter_map(|(at, bytes)| (bytes == START).then_some(at))
        .collect();
    let (mut pictures, mut begun) = (Vec::new(), 0);
    for (index, at) in starts.iter().enumerate() {
        let end = starts.get(index + 1).copied().unwrap_or(clip.len());
        // A slice, of a keyframe (5) or not (1), ends its picture.
        if matches!(clip[at + START.len()] & 0x1f, 1 | 5) {
            pictures.push(&clip[begun..end]);
            begun = end;
        }
    }
    pictures
}

/// What is on the air: which clip, and how far.
#[derive(Default)]
pub(super) struct Encoder {
    shows: Option<(Size, usize)>,
    next: usize,
    made: u64,
}

impl Encoder {
    /// The next picture of `colour`.
    pub(super) fn picture(&mut self, colour: usize, asked: &Asked) -> Encoded {
        let size = fitted(&shape(asked));
        let clip = if size.height == 720 { LOW } else { HIGH };
        let pictures = pictures(clip[colour]);
        let key = std::mem::take(&mut *asked.key.lock().unwrap_or_else(PoisonError::into_inner));
        if key || self.shows != Some((size, colour)) || self.next == pictures.len() {
            (self.shows, self.next) = (Some((size, colour)), 0);
        }
        let bytes = pictures[self.next].to_vec();
        self.next += 1;
        self.made += 1;
        Encoded {
            bytes,
            key: self.next == 1,
            size,
            at: Instant::now(),
            repeat: false,
            encoding: std::time::Duration::ZERO,
            skipped: 0,
            captured: self.made,
        }
    }
}

fn shape(asked: &Asked) -> Shape {
    *asked.shape.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_clip_is_a_keyframe_and_seven_pictures() {
        for clip in HIGH.into_iter().chain(LOW) {
            let pictures = pictures(clip);
            assert_eq!(pictures.len(), 8);
            let first = |p: &[u8]| p[START.len()] & 0x1f;
            assert_eq!(first(pictures[0]), 7, "its headers");
            assert!(pictures[1..].iter().all(|p| first(p) == 1));
            assert_eq!(pictures.concat(), clip);
        }
    }
}
