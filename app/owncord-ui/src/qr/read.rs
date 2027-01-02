//! Reading a QR code out of a picture of the camera, with the `rqrr` crate
//! (D-718).

use std::panic::{AssertUnwindSafe, catch_unwind};

use rqrr::PreparedImage;

/// The most pixels along the square that is read. A sign-in code has up to 69
/// modules along a side, so a third of this is enough.
const MAX_SIDE: usize = 1280;

/// The text of the code in the middle of a picture, if there is one: `bgra`
/// has four bytes a pixel, `width` and `height` of them.
pub(super) fn code_in(bgra: &[u8], width: usize, height: usize) -> Option<String> {
    let side = width.min(height);
    if side == 0 || bgra.len() != width.checked_mul(height)?.checked_mul(4)? {
        return None;
    }
    let (left, top) = ((width - side) / 2, (height - side) / 2);
    let step = side.div_ceil(MAX_SIDE);
    let grey = |x: usize, y: usize| {
        let at = ((top + y * step) * width + left + x * step) * 4;
        bgra.get(at..at + 3).map_or(0, brightness)
    };
    // What the camera sees comes from outside, and the reader indexes into it.
    let read = || {
        let mut image = PreparedImage::prepare_from_greyscale(side / step, side / step, grey);
        let grids = image.detect_grids();
        grids.iter().find_map(|g| g.decode().ok()).map(|(_, t)| t)
    };
    catch_unwind(AssertUnwindSafe(read)).ok().flatten()
}

/// Of blue, green and red, in the shares the eye sees them in.
fn brightness(bgr: &[u8]) -> u8 {
    let sum: u32 = bgr
        .iter()
        .zip([29_u32, 150, 77])
        .map(|(part, share)| u32::from(*part) * share)
        .sum();
    u8::try_from(sum >> 8).unwrap_or(u8::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::pictured;

    /// As long as the longest a server shows: a host, a code and a
    /// certificate's fingerprint.
    fn long() -> String {
        format!("https://ownc.example/scan#{}", "aB3-".repeat(50))
    }

    #[test]
    fn a_code_is_read_from_the_middle_of_a_picture() {
        for (width, height) in [(720, 1280), (1280, 720), (640, 640), (3000, 2600)] {
            let picture = pictured(&long(), width, height);
            assert_eq!(code_in(&picture, width, height), Some(long()), "{width}");
        }
    }

    #[test]
    fn no_code_is_read_where_there_is_none() {
        assert_eq!(code_in(&vec![120; 640 * 480 * 4], 640, 480), None);
        assert_eq!(code_in(&[], 0, 0), None);
        assert_eq!(code_in(&[1, 2, 3], 640, 480), None);
        assert_eq!(code_in(&[], usize::MAX, usize::MAX), None);
    }

    /// Torn and noisy pictures, as a camera that moves gives them.
    #[test]
    fn a_broken_picture_is_no_trouble() {
        let whole = pictured(&long(), 320, 320);
        let mut noise = 0x2545_u32;
        for round in 1..60_usize {
            let mut torn = whole.clone();
            for pixel in torn.as_chunks_mut::<4>().0 {
                noise ^= noise << 13;
                noise ^= noise >> 17;
                noise ^= noise << 5;
                if noise % 97 < u32::try_from(round).unwrap() {
                    pixel.fill((noise >> 8) as u8);
                }
            }
            let at = round * 4 * 320 * 4;
            torn.rotate_left(at % whole.len());
            if let Some(text) = code_in(&torn, 320, 320) {
                assert_eq!(text, long());
            }
        }
    }
}
