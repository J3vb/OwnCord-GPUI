//! A captured picture converted into a frame at the size to send.

use std::borrow::Cow;

use livekit::webrtc::native::yuv_helper;
use livekit::webrtc::prelude::I420Buffer;
use owncord_platform::screen::{Picture, Pixels, Size};

use super::capture::size_of;

pub(super) fn black(width: u32, height: u32) -> I420Buffer {
    let mut black = I420Buffer::new(width, height);
    let (y, u, v) = black.data_mut();
    y.fill(16);
    u.fill(128);
    v.fill(128);
    black
}

/// `part` in a black picture of `size`, so far from its left and top edge.
/// Both are even, as colour has half the resolution.
fn framed(part: &I420Buffer, (left, top): (u32, u32), size: Size) -> I420Buffer {
    let mut out = black(size.width, size.height);
    let (from, to, width) = (part.strides(), out.strides(), size_of(part).width);
    let (y, u, v) = part.data();
    let (y_out, u_out, v_out) = out.data_mut();
    let half = ((left / 2, top / 2), width.div_ceil(2));
    lay((y, from.0), (y_out, to.0), (left, top), width);
    lay((u, from.1), (u_out, to.1), half.0, half.1);
    lay((v, from.2), (v_out, to.2), half.0, half.1);
    out
}

/// Copies the rows of a plane, each with its bytes from row to row, into
/// another one.
fn lay(from: (&[u8], u32), to: (&mut [u8], u32), (left, top): (u32, u32), width: u32) {
    let (left, width) = (left as usize, width as usize);
    let below = (to.0.chunks_mut(to.1 as usize)).skip(top as usize);
    for (to, from) in below.zip(from.0.chunks(from.1 as usize)) {
        if let (Some(to), Some(from)) = (to.get_mut(left..left + width), from.get(..width)) {
            to.copy_from_slice(from);
        }
    }
}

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
            let from = u32::try_from(stride).ok()?;
            let mut whole = I420Buffer::new(even.width, even.height);
            let (y_to, u_to, v_to) = whole.strides();
            let (y, u, v) = whole.data_mut();
            yuv_helper::argb_to_i420(&bgra, from, y, y_to, u, u_to, v, v_to, w, h);
            let (left, top, part) = picture.place();
            if part != even {
                let (w, h) = (i32::try_from(part.width), i32::try_from(part.height));
                whole = whole.scale(w.ok()?, h.ok()?);
            }
            if part == picture.size {
                return Some(whole);
            }
            Some(framed(&whole, (left, top), picture.size))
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
    fn a_window_that_changes_its_shape_gets_black_beside_it() {
        // Red, twice as wide as high, in a video that is still a square.
        let bgra = [0, 0, 255, 0].repeat(16 * 8);
        let pixels = Pixels::Bgra {
            bgra: &bgra,
            stride: 64,
            size: Size {
                width: 16,
                height: 8,
            },
        };
        let out = taken(pixels, 8, 8).unwrap();
        assert_eq!((size_of(&out).width, size_of(&out).height), (8, 8));
        let (stride, half, _) = out.strides();
        let (y, u, v) = out.data();
        let red = |row: u32| {
            let (at, half) = ((row * stride + 4) as usize, (row / 2 * half + 2) as usize);
            y[at].abs_diff(81) <= 2 && u[half].abs_diff(90) <= 2 && v[half].abs_diff(240) <= 2
        };
        let rows: Vec<_> = (0..8).map(red).collect();
        let (no, yes) = ([false; 2], [true; 4]);
        assert_eq!(rows, [&no[..], &yes, &no].concat());
        assert_eq!((y[0], u[0], v[0]), (16, 128, 128));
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
