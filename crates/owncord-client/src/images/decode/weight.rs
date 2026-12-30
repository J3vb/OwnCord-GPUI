//! What decoding a picture takes in memory, from its header.

use std::io::Cursor;
use std::panic::{AssertUnwindSafe, catch_unwind};

use image::ImageDecoder as _;
use image::codecs::jpeg::JpegDecoder;

use super::{Fit, ImageFormat, fit_size, gif_decoder, png_decoder, sniff, webp_decoder};

/// The bytes that decoding `bytes` for `fit` holds at its peak: the whole
/// picture and, when it is made smaller, the buffer of the resize, which is
/// as wide as the picture and as high as the result with four floats per
/// pixel. 0 for what does not decode.
pub fn decode_weight(bytes: &[u8], fit: Fit) -> u64 {
    let sides = catch_unwind(AssertUnwindSafe(|| {
        let cursor = Cursor::new(bytes);
        Some(match sniff(bytes)? {
            ImageFormat::Png => png_decoder(cursor).ok()?.dimensions(),
            ImageFormat::Gif => gif_decoder(cursor).ok()?.dimensions(),
            ImageFormat::Webp => webp_decoder(cursor).ok()?.dimensions(),
            ImageFormat::Jpeg => JpegDecoder::new(cursor).ok()?.dimensions(),
        })
    }));
    let Ok(Some((w, h))) = sides else {
        return 0;
    };
    let whole = u64::from(w) * u64::from(h) * 4;
    if fit.width == 0 || fit.height == 0 || (w <= fit.width && h <= fit.height) {
        return whole;
    }
    whole + u64::from(w) * u64::from(fit_size(w, h, fit).1) * 16
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_that_is_made_smaller_weighs_the_buffer_of_the_resize_too() {
        let mut png = Vec::new();
        image::RgbImage::new(200, 100)
            .write_with_encoder(image::codecs::png::PngEncoder::new(&mut png))
            .unwrap();
        let fit = |width, height| Fit { width, height };
        assert_eq!(decode_weight(&png, fit(200, 100)), 80_000);
        assert_eq!(decode_weight(&png, fit(50, 50)), 80_000 + 200 * 25 * 16);
        assert_eq!(decode_weight(b"not a picture", fit(500, 500)), 0);
    }
}
