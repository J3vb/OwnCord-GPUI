//! One received frame to one picture for the screen.

use livekit::webrtc::prelude::{VideoBuffer, VideoRotation};
use livekit::webrtc::video_frame::VideoFormatType;
use owncord_voice_api::{Draw, Picture, PictureSize};

use super::Frame;

/// Whether a frame of this size is drawn (`owncord-parse`'s ceiling, the
/// current client's). Checked before anything is allocated for it.
pub(crate) fn fits(frame: &Frame) -> bool {
    owncord_parse::voice::remote_frame_fits(frame.buffer.width(), frame.buffer.height())
}

/// `frame` upright as a view wants it, in the largest size that fits there
/// with its own shape, and never enlarged: the graphics card does that
/// better.
pub(super) fn picture(frame: &Frame, draw: Draw) -> Option<Picture> {
    let mut picture = upright(frame, draw.size)?;
    if draw.mirrored {
        mirror(&mut picture);
    }
    Some(picture)
}

/// Swaps left and right.
fn mirror(picture: &mut Picture) {
    let row = picture.size.width.max(1) as usize * 4;
    for row in picture.bgra.chunks_exact_mut(row) {
        row.as_chunks_mut::<4>().0.reverse();
    }
}

/// The size of `frame` as it was sent, before it is turned upright.
fn lying(frame: &Frame) -> PictureSize {
    PictureSize {
        width: frame.buffer.width(),
        height: frame.buffer.height(),
    }
}

fn turned(frame: &Frame) -> bool {
    matches!(
        frame.rotation,
        VideoRotation::VideoRotation90 | VideoRotation::VideoRotation270
    )
}

/// The size of `frame` upright.
pub(super) fn sent(frame: &Frame) -> PictureSize {
    let size = lying(frame);
    if turned(frame) { flip(size) } else { size }
}

fn upright(frame: &Frame, within: PictureSize) -> Option<Picture> {
    let (sent, turned) = (lying(frame), turned(frame));
    // Scaled lying as it was sent, turned after that.
    let size = fit(sent, if turned { flip(within) } else { within });
    let mut i420 = frame.buffer.to_i420();
    let (width, height) = (
        i32::try_from(size.width).ok()?,
        i32::try_from(size.height).ok()?,
    );
    if size != sent {
        i420 = i420.scale(width, height);
    }
    let stride = size.width * 4;
    let mut bgra = vec![0; stride as usize * size.height as usize];
    // libyuv names it after the 32-bit word: bytes B, G, R, A.
    let i420: &dyn VideoBuffer = &i420;
    i420.to_argb(VideoFormatType::ARGB, &mut bgra, stride, width, height);
    Some(Picture {
        size: if turned { flip(size) } else { size },
        bgra: turn(bgra, size, frame.rotation),
    })
}

fn flip(size: PictureSize) -> PictureSize {
    PictureSize {
        width: size.height,
        height: size.width,
    }
}

/// The largest size of `sent`'s shape in `within`, at most `sent` itself and
/// at least one pixel each way.
fn fit(sent: PictureSize, within: PictureSize) -> PictureSize {
    if sent.width <= within.width && sent.height <= within.height {
        return sent;
    }
    let (w, h) = (u64::from(sent.width), u64::from(sent.height));
    let (max_w, max_h) = (u64::from(within.width), u64::from(within.height));
    let (w, h) = if w * max_h >= h * max_w {
        (max_w, h * max_w / w.max(1))
    } else {
        (w * max_h / h.max(1), max_h)
    };
    let side = |v: u64| u32::try_from(v).unwrap_or(u32::MAX).max(1);
    PictureSize {
        width: side(w),
        height: side(h),
    }
}

/// Which pixel of a `(w, h)` picture belongs at `(x, y)` of the turned one.
type SourceIndex = fn(x: usize, y: usize, w: usize, h: usize) -> usize;

/// The pixels of a `size` picture turned clockwise by `rotation`.
fn turn(bgra: Vec<u8>, size: PictureSize, rotation: VideoRotation) -> Vec<u8> {
    let (w, h) = (size.width as usize, size.height as usize);
    let (pixels, _) = bgra.as_chunks::<4>();
    let (out_w, out_h, from): (_, _, SourceIndex) = match rotation {
        VideoRotation::VideoRotation0 => return bgra,
        VideoRotation::VideoRotation90 => (h, w, |x, y, w, h| (h - 1 - x) * w + y),
        VideoRotation::VideoRotation180 => (w, h, |x, y, w, h| (h - 1 - y) * w + (w - 1 - x)),
        VideoRotation::VideoRotation270 => (h, w, |x, y, w, _| x * w + (w - 1 - y)),
    };
    let mut out = Vec::with_capacity(bgra.len());
    for y in 0..out_h {
        for x in 0..out_w {
            out.extend_from_slice(pixels.get(from(x, y, w, h)).unwrap_or(&[0; 4]));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use livekit::webrtc::prelude::{I420Buffer, VideoFrame};

    fn size(width: u32, height: u32) -> PictureSize {
        PictureSize { width, height }
    }

    #[test]
    fn a_picture_keeps_its_shape_and_is_never_enlarged() {
        for (sent, within, want) in [
            (size(1280, 720), size(320, 180), size(320, 180)),
            (size(1280, 720), size(320, 320), size(320, 180)),
            (size(720, 1280), size(320, 320), size(180, 320)),
            (size(640, 360), size(1920, 1080), size(640, 360)),
            (size(640, 360), size(1920, 200), size(355, 200)),
            // A shape so extreme that one side would round to nothing.
            (size(16_000, 2), size(100, 100), size(100, 1)),
        ] {
            assert_eq!(fit(sent, within), want, "{sent:?} in {within:?}");
        }
    }

    /// A grey frame with a white left half.
    fn frame(width: u32, height: u32, rotation: VideoRotation) -> Frame {
        let mut buffer = I420Buffer::new(width, height);
        let (stride, _, _) = buffer.strides();
        let (y, u, v) = buffer.data_mut();
        for (i, luma) in y.iter_mut().enumerate() {
            let left = i % stride as usize * 2 < width as usize;
            *luma = if left { 235 } else { 16 };
        }
        u.fill(128);
        v.fill(128);
        VideoFrame::new(rotation, Box::new(buffer))
    }

    #[test]
    fn a_frame_becomes_an_upright_picture_of_the_wanted_size() {
        let white = |p: &Picture, x: usize, y: usize| {
            let (pixels, _) = p.bgra.as_chunks::<4>();
            let [b, g, r, a] = pixels[y * p.size.width as usize + x];
            assert_eq!(a, 255);
            assert!(b == g && g == r, "grey stays grey");
            b > 200
        };
        let flat = upright(&frame(64, 32, VideoRotation::VideoRotation0), size(16, 16)).unwrap();
        assert_eq!(flat.size, size(16, 8));
        assert_eq!(flat.bgra.len(), 16 * 8 * 4);
        assert!(white(&flat, 1, 4) && !white(&flat, 14, 4));

        let mut swapped = flat.clone();
        mirror(&mut swapped);
        assert!(!white(&swapped, 1, 4) && white(&swapped, 14, 4));

        // The left half ends up on top, right and below.
        let turned = |rotation| upright(&frame(64, 32, rotation), size(16, 16)).unwrap();
        let p = turned(VideoRotation::VideoRotation90);
        assert_eq!(p.size, size(8, 16));
        assert!(white(&p, 4, 1) && !white(&p, 4, 14));
        let p = turned(VideoRotation::VideoRotation180);
        assert_eq!(p.size, size(16, 8));
        assert!(!white(&p, 1, 4) && white(&p, 14, 4));
        let p = turned(VideoRotation::VideoRotation270);
        assert_eq!(p.size, size(8, 16));
        assert!(!white(&p, 4, 1) && white(&p, 4, 14));
    }

    #[test]
    fn a_frame_past_the_ceiling_is_not_drawn() {
        assert!(fits(&frame(64, 32, VideoRotation::VideoRotation0)));
        assert!(!fits(&frame(16_386, 2, VideoRotation::VideoRotation0)));
    }
}
