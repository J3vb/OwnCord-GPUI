//! A captured picture converted into a frame at the size to send.

use std::borrow::Cow;

use livekit::webrtc::native::yuv_helper;
use livekit::webrtc::prelude::I420Buffer;
use owncord_platform::screen::{Picture, Pixels, Size};

/// `plane` with `rows` rows of `row` bytes, `stride` apart, all whole: the
/// conversions below want the last one to have its padding too, which a card
/// leaves out (G-654). `None` when a row is missing.
fn whole(plane: &[u8], stride: usize, row: u32, rows: u32) -> Option<Cow<'_, [u8]>> {
    let (row, before) = (row as usize, (rows as usize).checked_sub(1)?);
    let start = stride.checked_mul(before)?;
    let end = start.checked_add(stride)?;
    if row > stride || plane.len() < start.checked_add(row)? {
        return None;
    }
    if plane.len() >= end {
        return Some(Cow::Borrowed(plane));
    }
    let mut padded = Vec::with_capacity(end);
    padded.extend_from_slice(plane);
    padded.resize(end, 0);
    Some(Cow::Owned(padded))
}

/// The picture as a frame of its own, at the size to send.
pub(super) fn i420(picture: &Picture<'_>) -> Option<I420Buffer> {
    match picture.pixels {
        Pixels::Nv12 { y, uv, stride } => nv12(y, uv, stride, picture.size),
        Pixels::Bgra { bgra, stride, size } => {
            let even = Size {
                width: size.width & !1,
                height: size.height & !1,
            };
            let (row, w, h) = (
                even.width.checked_mul(4)?,
                i32::try_from(even.width).ok()?,
                i32::try_from(even.height).ok()?,
            );
            if w == 0 || h == 0 {
                return None;
            }
            let bgra = whole(bgra, stride, row, even.height)?;
            let brightness = even.width as usize * even.height as usize;
            let mut both = vec![0; brightness + brightness / 2];
            let (y, uv) = both.split_at_mut(brightness);
            yuv_helper::argb_to_nv12(
                &bgra,
                u32::try_from(stride).ok()?,
                y,
                even.width,
                uv,
                even.width,
                w,
                h,
            );
            let mut whole = nv12(y, uv, even.width as usize, even)?;
            if picture.size == even {
                return Some(whole);
            }
            let (w, h) = (picture.size.width.max(2), picture.size.height.max(2));
            Some(whole.scale(i32::try_from(w).ok()?, i32::try_from(h).ok()?))
        }
    }
}

fn nv12(y: &[u8], uv: &[u8], stride: usize, size: Size) -> Option<I420Buffer> {
    let Size { width, height } = size;
    let halves = height.div_ceil(2);
    let (w, h) = (i32::try_from(width).ok()?, i32::try_from(height).ok()?);
    if w == 0 || h == 0 {
        return None;
    }
    let y = whole(y, stride, width, height)?;
    let uv = whole(uv, stride, width.next_multiple_of(2), halves)?;
    let from = u32::try_from(stride).ok()?;
    let mut out = I420Buffer::new(width, height);
    let (y_to, u_to, v_to) = out.strides();
    let (y_out, u_out, v_out) = out.data_mut();
    yuv_helper::nv12_to_i420(
        &y, from, &uv, from, y_out, y_to, u_out, u_to, v_out, v_to, w, h,
    );
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::super::capture::size_of;
    use super::*;

    fn taken(pixels: Pixels<'_>, width: u32, height: u32) -> Option<I420Buffer> {
        i420(&Picture {
            pixels,
            size: Size { width, height },
            at: std::time::Instant::now(),
            repeat: false,
        })
    }

    #[test]
    fn a_picture_scaled_by_the_card_is_taken_as_it_is() {
        // Rows of 6 bytes for a picture 4 wide.
        let y: Vec<u8> = (0..12).collect();
        // The card leaves out the padding of the last row.
        let uv = [100, 200, 101, 201];
        let out = taken(
            Pixels::Nv12 {
                y: &y,
                uv: &uv,
                stride: 6,
            },
            4,
            2,
        )
        .unwrap();
        let (y_to, ..) = out.strides();
        let (y_out, u, v) = out.data();
        assert_eq!(y_out[..4], [0, 1, 2, 3]);
        assert_eq!(y_out[y_to as usize..][..4], [6, 7, 8, 9]);
        assert_eq!((&u[..2], &v[..2]), (&[100, 101][..], &[200, 201][..]));
    }

    #[test]
    fn a_picture_as_the_screen_shows_it_gets_video_colours_and_its_size() {
        // Red, in rows of 6 pixels; the last one ends with the picture.
        for (width, height) in [(5, 5), (4, 4), (6, 4)] {
            let bgra = [0, 0, 255, 0].repeat(6 * (height as usize - 1) + width as usize);
            let pixels = Pixels::Bgra {
                bgra: &bgra,
                stride: 24,
                size: Size { width, height },
            };
            let out = taken(pixels, 2, 2).unwrap();
            assert_eq!(size_of(&out).width, 2);
            let (y, u, v) = out.data();
            // BT.601 in limited range.
            for (got, want) in [(y[0], 81), (u[0], 90), (v[0], 240)] {
                assert!(got.abs_diff(want) <= 2, "{got} is not {want}");
            }
        }
    }

    #[test]
    fn a_picture_with_too_few_bytes_is_left_out() {
        let short = Pixels::Nv12 {
            y: &[0; 15],
            uv: &[0; 8],
            stride: 4,
        };
        assert!(taken(short, 4, 4).is_none());
        let narrow = Pixels::Nv12 {
            y: &[0; 64],
            uv: &[0; 64],
            stride: 2,
        };
        assert!(taken(narrow, 4, 4).is_none());
        let bgra = Pixels::Bgra {
            bgra: &[0; 63],
            stride: 16,
            size: Size {
                width: 4,
                height: 4,
            },
        };
        assert!(taken(bgra, 4, 4).is_none());
    }
}
