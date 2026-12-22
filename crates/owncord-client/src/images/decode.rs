//! Still-image decoding under limits (IMG-1..IMG-4).
//!
//! The format comes from the magic bytes (IMG-2) and each format goes
//! through its own decoder (`png`, `zune-jpeg`, `gif`, `image-webp` behind
//! `image::codecs`); the generic `image` entry points are banned by lint
//! (IMG-1). The header is checked before any pixel is decoded (IMG-3), the
//! decoders get the same limits, and a panic inside a decoder is a failure,
//! never a crash (IMG-4). The output is BGRA, the order GPUI draws, scaled
//! down to the size it is shown at.
//!
//! An animation decodes to its first frame in [`decode`]; `animate` hands
//! out its frames one at a time (section 9.8), so only the few being shown
//! are ever held.

use std::io::Cursor;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::time::Duration;

use image::codecs::bmp::BmpDecoder;
use image::codecs::gif::GifDecoder;
use image::codecs::jpeg::JpegDecoder;
use image::codecs::png::PngDecoder;
use image::codecs::webp::WebPDecoder;
use image::imageops::FilterType;
use image::{AnimationDecoder, DynamicImage, ImageDecoder, RgbaImage};

/// Largest input accepted, in bytes (IMG-3).
pub const MAX_INPUT_BYTES: usize = 16 * 1024 * 1024;
/// Largest side, in pixels (IMG-3).
pub const MAX_SIDE: u32 = 16_384;
/// Most pixels of a still image (IMG-3).
pub const MAX_STILL_PIXELS: u64 = 40_000_000;
/// Most pixels of one animation frame (IMG-3).
pub const MAX_FRAME_PIXELS: u64 = 16_000_000;
/// Most frames of an animation played (IMG-3); it starts over after them.
pub const MAX_FRAMES: usize = 1_000;
/// Most bytes a decoder may allocate (IMG-3).
pub const MAX_DECODED_BYTES: u64 = 256 * 1024 * 1024;

/// An image format this client decodes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ImageFormat {
    /// PNG (and APNG).
    Png,
    /// JPEG.
    Jpeg,
    /// GIF.
    Gif,
    /// WebP.
    Webp,
}

/// The format named by `bytes`' magic number, if it is one this client
/// decodes. Content-Type and file extension are never consulted.
pub fn sniff(bytes: &[u8]) -> Option<ImageFormat> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some(ImageFormat::Png)
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some(ImageFormat::Jpeg)
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some(ImageFormat::Gif)
    } else if bytes.len() >= 12 && bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WEBP" {
        Some(ImageFormat::Webp)
    } else {
        None
    }
}

/// The box an image is shown in, in device pixels: the decode scales down
/// to fit it (keeping the aspect ratio) and never scales up.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Fit {
    /// Widest shown width.
    pub width: u32,
    /// Tallest shown height.
    pub height: u32,
}

/// Why an image did not decode. Every case shows a placeholder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum DecodeFailure {
    /// The bytes are not PNG, JPEG, GIF or WebP.
    #[error("not a supported image format")]
    Unsupported,
    /// Over an input, side, pixel or allocation limit.
    #[error("image over the size limits")]
    TooLarge,
    /// Damaged data, or the decoder failed.
    #[error("image data could not be decoded")]
    Corrupt,
}

/// A decoded still image, BGRA, scaled to its [`Fit`].
#[derive(Clone, PartialEq, Eq)]
pub struct DecodedImage {
    /// The source format.
    pub format: ImageFormat,
    /// The source size before scaling (after EXIF orientation).
    pub source_width: u32,
    /// See `source_width`.
    pub source_height: u32,
    /// Whether the source has more than one frame (only the first is here).
    pub animated: bool,
    pixels: RgbaImage,
}

impl std::fmt::Debug for DecodedImage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DecodedImage")
            .field("format", &self.format)
            .field("source", &(self.source_width, self.source_height))
            .field("size", &self.pixels.dimensions())
            .field("animated", &self.animated)
            .finish()
    }
}

impl DecodedImage {
    /// Shown width in pixels.
    pub fn width(&self) -> u32 {
        self.pixels.width()
    }

    /// Shown height in pixels.
    pub fn height(&self) -> u32 {
        self.pixels.height()
    }

    /// The BGRA bytes, row by row.
    pub fn bgra(&self) -> &[u8] {
        self.pixels.as_raw()
    }

    /// Bytes held, for cache weighing.
    pub fn byte_size(&self) -> usize {
        self.pixels.as_raw().len()
    }

    /// The frame GPUI's `RenderImage` takes (BGRA, as it expects).
    pub fn into_frame(self) -> image::Frame {
        image::Frame::new(self.pixels)
    }
}

/// Decodes `bytes` as a still image scaled to `fit` (or full size with
/// `None`). Runs on a worker thread; never panics.
///
/// # Errors
///
/// [`DecodeFailure`] for unsupported, oversized or damaged input.
pub fn decode(bytes: &[u8], fit: Option<Fit>) -> Result<DecodedImage, DecodeFailure> {
    if bytes.len() > MAX_INPUT_BYTES {
        return Err(DecodeFailure::TooLarge);
    }
    let format = sniff(bytes).ok_or(DecodeFailure::Unsupported)?;
    catch_unwind(AssertUnwindSafe(|| decode_inner(bytes, format, fit)))
        .unwrap_or(Err(DecodeFailure::Corrupt))
}

fn decode_inner(
    bytes: &[u8],
    format: ImageFormat,
    fit: Option<Fit>,
) -> Result<DecodedImage, DecodeFailure> {
    let cursor = Cursor::new(bytes);
    let (image, animated) = match format {
        ImageFormat::Png => {
            let d = PngDecoder::new(cursor).map_err(fail)?;
            let animated = d.is_apng().map_err(fail)?;
            (still(d, animated)?, animated)
        }
        ImageFormat::Jpeg => (
            still(JpegDecoder::new(cursor).map_err(fail)?, false)?,
            false,
        ),
        ImageFormat::Gif => {
            let first = still(GifDecoder::new(cursor).map_err(fail)?, true)?;
            // Only reading a second frame tells an animation from a still.
            let mut again = GifDecoder::new(Cursor::new(bytes)).map_err(fail)?;
            limit(&mut again, true)?;
            let animated = matches!(again.into_frames().nth(1), Some(Ok(_)));
            (first, animated)
        }
        ImageFormat::Webp => {
            let d = WebPDecoder::new(cursor).map_err(fail)?;
            let animated = d.has_animation();
            (still(d, animated)?, animated)
        }
    };
    Ok(finished(image, format, animated, fit))
}

fn finished(
    image: DynamicImage,
    format: ImageFormat,
    animated: bool,
    fit: Option<Fit>,
) -> DecodedImage {
    let (source_width, source_height) = (image.width(), image.height());
    let mut pixels = scaled(image, fit);
    for px in pixels.pixels_mut() {
        px.0.swap(0, 2);
    }
    DecodedImage {
        format,
        source_width,
        source_height,
        animated,
        pixels,
    }
}

/// Decodes the animation `bytes` once through, handing each frame, scaled to
/// `fit`, and the time it shows to `emit` until that returns `false`. Returns
/// how many it handed out. Runs on a worker thread; never panics.
///
/// # Errors
///
/// [`DecodeFailure`] as [`decode`], also part way: frames already handed out
/// stay good.
pub fn animate(
    bytes: &[u8],
    fit: Fit,
    mut emit: impl FnMut(DecodedImage, Duration) -> bool,
) -> Result<usize, DecodeFailure> {
    if bytes.len() > MAX_INPUT_BYTES {
        return Err(DecodeFailure::TooLarge);
    }
    let format = sniff(bytes).ok_or(DecodeFailure::Unsupported)?;
    catch_unwind(AssertUnwindSafe(|| {
        let cursor = Cursor::new(bytes);
        let frames = match format {
            ImageFormat::Png => {
                let mut d = PngDecoder::new(cursor).map_err(fail)?;
                limit(&mut d, true)?;
                d.apng().map_err(fail)?.into_frames()
            }
            ImageFormat::Gif => {
                let mut d = GifDecoder::new(cursor).map_err(fail)?;
                limit(&mut d, true)?;
                d.into_frames()
            }
            ImageFormat::Webp => {
                let mut d = WebPDecoder::new(cursor).map_err(fail)?;
                limit(&mut d, true)?;
                d.into_frames()
            }
            ImageFormat::Jpeg => return Err(DecodeFailure::Unsupported),
        };
        let mut count = 0;
        for frame in frames.take(MAX_FRAMES) {
            let frame = frame.map_err(fail)?;
            let shown = shown_for(frame.delay().into());
            let image = DynamicImage::ImageRgba8(frame.into_buffer());
            count += 1;
            if !emit(finished(image, format, true, Some(fit)), shown) {
                break;
            }
        }
        Ok(count)
    }))
    .unwrap_or(Err(DecodeFailure::Corrupt))
}

/// The longest a frame shows: a file may ask for hours.
const MAX_FRAME_TIME: Duration = Duration::from_secs(60);

/// How long a frame shows: browsers draw a delay of 10 ms or less as 100 ms,
/// and files are made with that in mind.
fn shown_for(delay: Duration) -> Duration {
    if delay <= Duration::from_millis(10) {
        Duration::from_millis(100)
    } else {
        delay.min(MAX_FRAME_TIME)
    }
}

/// Checks the header and sets the decoder's limits (IMG-3).
fn limit(decoder: &mut impl ImageDecoder, animated: bool) -> Result<(), DecodeFailure> {
    let (w, h) = decoder.dimensions();
    let pixels = u64::from(w) * u64::from(h);
    let cap = if animated {
        MAX_FRAME_PIXELS
    } else {
        MAX_STILL_PIXELS
    };
    if w == 0 || h == 0 {
        return Err(DecodeFailure::Corrupt);
    }
    if w > MAX_SIDE || h > MAX_SIDE || pixels > cap {
        return Err(DecodeFailure::TooLarge);
    }
    if decoder.total_bytes() > MAX_DECODED_BYTES {
        return Err(DecodeFailure::TooLarge);
    }
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(MAX_DECODED_BYTES);
    decoder.set_limits(limits).map_err(fail)
}

/// The first frame, oriented, decoded within the limits.
fn still(mut decoder: impl ImageDecoder, animated: bool) -> Result<DynamicImage, DecodeFailure> {
    limit(&mut decoder, animated)?;
    let orientation = decoder.orientation().ok();
    let mut image = DynamicImage::from_decoder(decoder).map_err(fail)?;
    if let Some(o) = orientation {
        image.apply_orientation(o);
    }
    Ok(image)
}

fn scaled(image: DynamicImage, fit: Option<Fit>) -> RgbaImage {
    let (w, h) = (image.width(), image.height());
    let Some(fit) = fit.filter(|f| f.width > 0 && f.height > 0) else {
        return image.into_rgba8();
    };
    if w <= fit.width && h <= fit.height {
        return image.into_rgba8();
    }
    let (nw, nh) = fit_size(w, h, fit);
    image
        .resize_exact(nw, nh, FilterType::Triangle)
        .into_rgba8()
}

/// The largest size with `w:h`'s aspect ratio inside `fit`, at least 1x1.
pub fn fit_size(w: u32, h: u32, fit: Fit) -> (u32, u32) {
    let (w64, h64) = (u64::from(w.max(1)), u64::from(h.max(1)));
    let (fw, fh) = (u64::from(fit.width.max(1)), u64::from(fit.height.max(1)));
    // Scale by the tighter of the two ratios, in integers.
    let (nw, nh) = if w64 * fh >= h64 * fw {
        (fw, (h64 * fw / w64).max(1))
    } else {
        ((w64 * fh / h64).max(1), fh)
    };
    (
        u32::try_from(nw).unwrap_or(u32::MAX),
        u32::try_from(nh).unwrap_or(u32::MAX),
    )
}

/// Encodes `width` x `height` BGRA pixels, row by row, as a PNG (the image
/// viewer's Copy, UI-22); `None` when the bytes do not match the size or
/// encoding fails.
pub fn encode_png(width: u32, height: u32, bgra: &[u8]) -> Option<Vec<u8>> {
    let want = u64::from(width) * u64::from(height) * 4;
    if want == 0 || u64::try_from(bgra.len()).ok()? != want {
        return None;
    }
    let mut rgba = bgra.to_vec();
    for px in rgba.as_chunks_mut::<4>().0 {
        px.swap(0, 2);
    }
    let mut out = Vec::new();
    image::ImageEncoder::write_image(
        image::codecs::png::PngEncoder::new(&mut out),
        &rgba,
        width,
        height,
        image::ExtendedColorType::Rgba8,
    )
    .ok()?;
    Some(out)
}

/// A bitmap from this device's clipboard as a PNG, within the limits of
/// [`decode`]; `None` when it is none or too large. BMP is not among the
/// formats [`decode`] takes, so nothing from a server gets here.
pub fn bmp_to_png(bytes: &[u8]) -> Option<Vec<u8>> {
    catch_unwind(AssertUnwindSafe(|| {
        let decoder = BmpDecoder::new(Cursor::new(bytes)).ok()?;
        let image = still(decoder, false).ok()?;
        let mut out = Cursor::new(Vec::new());
        image.write_to(&mut out, image::ImageFormat::Png).ok()?;
        Some(out.into_inner())
    }))
    .ok()?
}

fn fail(e: image::ImageError) -> DecodeFailure {
    match e {
        image::ImageError::Limits(_) => DecodeFailure::TooLarge,
        image::ImageError::Unsupported(_) => DecodeFailure::Unsupported,
        _ => DecodeFailure::Corrupt,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::codecs::gif::GifEncoder;
    use image::codecs::jpeg::JpegEncoder;
    use image::codecs::png::PngEncoder;
    use image::codecs::webp::WebPEncoder;
    use image::{ExtendedColorType, ImageEncoder, Rgba};

    #[test]
    fn a_clipboard_bitmap_becomes_a_png() {
        let mut bmp = Cursor::new(Vec::new());
        red(3, 2)
            .write_to(&mut bmp, image::ImageFormat::Bmp)
            .unwrap();
        let bmp = bmp.into_inner();
        assert_eq!(decode(&bmp, None).err(), Some(DecodeFailure::Unsupported));
        let png = decode(&bmp_to_png(&bmp).unwrap(), None).unwrap();
        assert_eq!(
            (png.format, png.width(), png.height()),
            (ImageFormat::Png, 3, 2)
        );
        assert!(bmp_to_png(&bmp[..20]).is_none());
        assert!(bmp_to_png(b"BM").is_none());
    }

    fn red(w: u32, h: u32) -> RgbaImage {
        RgbaImage::from_pixel(w, h, Rgba([255, 0, 0, 255]))
    }

    fn png(img: &RgbaImage) -> Vec<u8> {
        let mut out = Vec::new();
        PngEncoder::new(&mut out)
            .write_image(
                img.as_raw(),
                img.width(),
                img.height(),
                ExtendedColorType::Rgba8,
            )
            .unwrap();
        out
    }

    fn encoded(format: ImageFormat, img: &RgbaImage) -> Vec<u8> {
        let mut out = Vec::new();
        let (w, h) = img.dimensions();
        match format {
            ImageFormat::Png => return png(img),
            ImageFormat::Jpeg => {
                let rgb = DynamicImage::ImageRgba8(img.clone()).into_rgb8();
                JpegEncoder::new(&mut out)
                    .write_image(rgb.as_raw(), w, h, ExtendedColorType::Rgb8)
                    .unwrap();
            }
            ImageFormat::Gif => {
                GifEncoder::new(&mut out)
                    .encode(img.as_raw(), w, h, ExtendedColorType::Rgba8)
                    .unwrap();
            }
            ImageFormat::Webp => {
                WebPEncoder::new_lossless(&mut out)
                    .write_image(img.as_raw(), w, h, ExtendedColorType::Rgba8)
                    .unwrap();
            }
        }
        out
    }

    /// A GIF header (logical screen) of any size with one 1x1 frame.
    fn gif_header(w: u16, h: u16) -> Vec<u8> {
        let mut b = b"GIF89a".to_vec();
        b.extend_from_slice(&w.to_le_bytes());
        b.extend_from_slice(&h.to_le_bytes());
        b.extend_from_slice(&[0x80, 0, 0]); // global table of 2 colours
        b.extend_from_slice(&[0, 0, 0, 255, 255, 255]);
        b.extend_from_slice(&[0x2C, 0, 0, 0, 0, 1, 0, 1, 0, 0]); // image descriptor
        b.extend_from_slice(&[2, 2, 0x4C, 0x01, 0, 0x3B]);
        b
    }

    /// A 4 x 2 GIF of red, green and blue frames shown for `delays` ms.
    fn gif(delays: &[u32]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut e = GifEncoder::new(&mut out);
        for (i, &ms) in delays.iter().enumerate() {
            let mut px = [0, 0, 0, 255];
            px[i % 3] = 255;
            let img = RgbaImage::from_pixel(4, 2, Rgba(px));
            let delay = image::Delay::from_numer_denom_ms(ms, 1);
            e.encode_frame(image::Frame::from_parts(img, 0, 0, delay))
                .unwrap();
        }
        drop(e);
        out
    }

    #[test]
    fn an_animation_hands_out_its_frames_scaled_with_their_times() {
        let fit = Fit {
            width: 2,
            height: 2,
        };
        let bytes = gif(&[50, 0, 2000]);
        assert!(decode(&bytes, None).unwrap().animated);
        let mut seen = Vec::new();
        let n = animate(&bytes, fit, |f, d| {
            // BGRA: the strongest channel names the colour.
            let px = &f.bgra()[..3];
            let top = (0..3).max_by_key(|&i| px[i]).unwrap();
            seen.push((f.width(), f.height(), top, d.as_millis()));
            true
        });
        assert_eq!(n, Ok(3));
        assert_eq!(seen, [(2, 1, 2, 50), (2, 1, 1, 100), (2, 1, 0, 2000)]);
        assert_eq!(animate(&bytes, fit, |_, _| false), Ok(1), "stops when told");
    }

    #[test]
    fn a_still_does_not_animate_and_damage_ends_it() {
        assert!(!decode(&gif(&[50]), None).unwrap().animated);
        let fit = Fit {
            width: 8,
            height: 8,
        };
        for f in [ImageFormat::Png, ImageFormat::Jpeg] {
            let frames = animate(&encoded(f, &red(4, 4)), fit, |_, _| true);
            assert!(!matches!(frames, Ok(2..)), "{frames:?}");
        }
        let bytes = gif(&[50, 50, 50]);
        let mut n = 0;
        let cut = animate(&bytes[..bytes.len() * 3 / 5], fit, |_, _| {
            n += 1;
            true
        });
        assert!(n < 3 && cut != Ok(3));
        let huge = animate(&gif_header(5000, 5000), fit, |_, _| true);
        assert_eq!(huge, Err(DecodeFailure::TooLarge));
    }

    #[test]
    fn every_format_decodes_by_its_magic_bytes_to_bgra() {
        for f in [
            ImageFormat::Png,
            ImageFormat::Jpeg,
            ImageFormat::Gif,
            ImageFormat::Webp,
        ] {
            let bytes = encoded(f, &red(8, 4));
            assert_eq!(sniff(&bytes), Some(f));
            let d = decode(&bytes, None).unwrap();
            assert_eq!((d.format, d.width(), d.height()), (f, 8, 4));
            let px = &d.bgra()[..4];
            assert!(
                px[0] < 16 && px[1] < 16 && px[2] > 230 && px[3] == 255,
                "{f:?}: {px:?}"
            );
            assert!(!d.animated);
        }
    }

    #[test]
    fn other_formats_are_refused_whatever_they_claim() {
        assert_eq!(decode(b"BM\0\0\0\0", None), Err(DecodeFailure::Unsupported));
        assert_eq!(
            decode(b"<svg xmlns=", None),
            Err(DecodeFailure::Unsupported)
        );
        assert_eq!(decode(b"", None), Err(DecodeFailure::Unsupported));
    }

    /// Edge case 1: a header that claims a huge image is refused before any
    /// pixel buffer is allocated.
    #[test]
    fn oversized_headers_are_refused_before_decoding() {
        assert_eq!(
            decode(&gif_header(20_000, 1), None),
            Err(DecodeFailure::TooLarge)
        );
        // 5,000 x 5,000 = 25 MP: over the per-frame cap for a GIF.
        assert_eq!(
            decode(&gif_header(5_000, 5_000), None),
            Err(DecodeFailure::TooLarge)
        );
        assert!(decode(&gif_header(2, 2), None).is_ok());
        let big = vec![0u8; MAX_INPUT_BYTES + 1];
        assert_eq!(decode(&big, None), Err(DecodeFailure::TooLarge));
    }

    /// Edge case 2: damaged or cut-off data fails cleanly, never panics.
    #[test]
    fn truncated_or_damaged_data_fails_cleanly() {
        for f in [
            ImageFormat::Png,
            ImageFormat::Jpeg,
            ImageFormat::Gif,
            ImageFormat::Webp,
        ] {
            let bytes = encoded(f, &red(64, 64));
            for cut in [12, bytes.len() / 2] {
                let r = decode(&bytes[..cut], None);
                assert!(r.is_err() || f == ImageFormat::Jpeg, "{f:?} cut at {cut}");
            }
            // Only the trailer missing: may still decode; must not panic.
            let _ = decode(&bytes[..bytes.len() - 1], None);
            let mut flipped = bytes.clone();
            for b in flipped.iter_mut().skip(20).step_by(7) {
                *b ^= 0x5A;
            }
            let _ = decode(&flipped, None);
        }
    }

    #[test]
    fn scaling_fits_the_box_and_never_enlarges() {
        let bytes = png(&red(400, 200));
        let d = decode(
            &bytes,
            Some(Fit {
                width: 100,
                height: 100,
            }),
        )
        .unwrap();
        assert_eq!((d.width(), d.height()), (100, 50));
        assert_eq!((d.source_width, d.source_height), (400, 200));
        let d = decode(
            &bytes,
            Some(Fit {
                width: 1000,
                height: 1000,
            }),
        )
        .unwrap();
        assert_eq!((d.width(), d.height()), (400, 200));
        assert_eq!(d.byte_size(), 400 * 200 * 4);
    }

    #[test]
    fn fit_size_keeps_the_aspect_ratio() {
        let f = |w, h| Fit {
            width: w,
            height: h,
        };
        assert_eq!(fit_size(1920, 1080, f(400, 300)), (400, 225));
        assert_eq!(fit_size(1080, 1920, f(400, 300)), (168, 300));
        assert_eq!(fit_size(10_000, 1, f(100, 100)), (100, 1));
        assert_eq!(fit_size(0, 0, f(0, 0)), (1, 1));
    }

    #[test]
    fn debug_shows_sizes_only() {
        let d = decode(&png(&red(2, 2)), None).unwrap();
        assert!(format!("{d:?}").contains("DecodedImage"));
        let frame = d.into_frame();
        assert_eq!(frame.buffer().dimensions(), (2, 2));
    }

    #[test]
    fn encode_png_round_trips_bgra_and_refuses_a_wrong_size() {
        let mut bgra = Vec::new();
        for _ in 0..6 {
            bgra.extend_from_slice(&[0, 0, 255, 255]);
        }
        let png = encode_png(3, 2, &bgra).unwrap();
        let back = decode(&png, None).unwrap();
        assert_eq!((back.width(), back.height()), (3, 2));
        assert_eq!(back.bgra(), bgra.as_slice());
        assert_eq!(encode_png(3, 3, &bgra), None);
        assert_eq!(encode_png(0, 0, &[]), None);
    }
}
