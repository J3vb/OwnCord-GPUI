//! How large a video's player is in its message, as the current client has it
//! (J3vb/OwnCord `Client/src/features/messaging/content/attachmentVideo.ts`,
//! `sizeVideo`): the shape of the video, scaled down to the box a picture
//! gets.
//!
//! Pure: sizes in logical pixels, no GPUI.

const MAX_WIDTH: f32 = 400.;
const MAX_HEIGHT: f32 = 300.;
/// Narrower the controls do not fit.
const MIN_WIDTH: f32 = 120.;

/// The box of a player: its largest width, and the width over the height.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VideoBox {
    /// The width it has where there is room.
    pub width: f32,
    /// The width over the height, kept when there is less room.
    pub ratio: f32,
}

/// The box for a video of `size` pixels, or for one whose size is not known
/// yet. One that is too narrow gets a wider box, with black beside it once
/// that box would be too tall.
pub fn video_box(size: Option<(u32, u32)>) -> VideoBox {
    let Some((w, h)) = size.filter(|(w, h)| *w > 0 && *h > 0) else {
        return VideoBox {
            width: MAX_WIDTH,
            ratio: 16. / 9.,
        };
    };
    let (w, h) = (w as f32, h as f32);
    let scale = (MAX_WIDTH / w).min(MAX_HEIGHT / h).min(1.);
    let scaled = (w * scale).round();
    let width = scaled.max(MIN_WIDTH);
    let fits = scaled >= MIN_WIDTH || width * h / w <= MAX_HEIGHT;
    VideoBox {
        width,
        ratio: if fits { w / h } else { width / MAX_HEIGHT },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_box_has_the_shape_of_its_video() {
        for (size, width, height) in [
            (None, 400., 225.),
            (Some((0, 720)), 400., 225.),
            (Some((1920, 1080)), 400., 225.),
            (Some((320, 240)), 320., 240.),
            // Held upright.
            (Some((1080, 1920)), 169., 300.),
            // Too narrow for its controls: wider, and then black beside it.
            (Some((60, 100)), 120., 200.),
            (Some((100, 1000)), 120., 300.),
        ] {
            let found = video_box(size);
            assert_eq!(found.width, width, "{size:?}");
            let tall = found.width / found.ratio;
            assert!((tall - height).abs() < 1., "{size:?}: {tall}");
        }
    }
}
