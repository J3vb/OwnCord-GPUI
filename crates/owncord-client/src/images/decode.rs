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
/// Most bytes a PNG's header and metadata may take up once unpacked
/// (IMG-3).
const MAX_METADATA_BYTES: u64 = 32 * 1024 * 1024;
/// Most bytes of colour profile an animated PNG may hold while it plays,
/// outside its frames' budget (IMG-3).
const MAX_ANIMATION_PROFILE_BYTES: usize = 1024 * 1024;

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

    /// The pixels as RGBA, for the encoders.
    pub(super) fn into_rgba(mut self) -> RgbaImage {
        for px in self.pixels.pixels_mut() {
            px.0.swap(0, 2);
        }
        self.pixels
    }

    /// The picture with every pixel spread over about `radius` px; 0 leaves
    /// it sharp.
    #[must_use]
    pub fn blurred(mut self, radius: u8) -> Self {
        if radius > 0 {
            self.pixels = image::imageops::fast_blur(&self.pixels, f32::from(radius));
        }
        self
    }

    /// The picture as a JPEG; what is see-through is over black. `None` when
    /// encoding fails.
    pub fn to_jpeg(&self) -> Option<Vec<u8>> {
        let rgb: Vec<u8> = (self.pixels.pixels())
            .flat_map(|px| {
                let [b, g, r, a] = px.0;
                [r, g, b].map(|v| (u16::from(v) * u16::from(a) / 255) as u8)
            })
            .collect();
        let mut out = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 85)
            .encode(
                &rgb,
                self.width(),
                self.height(),
                image::ExtendedColorType::Rgb8,
            )
            .ok()?;
        Some(out)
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
    decode_with(bytes, fit, Shape::Whole)
}

/// How a picture goes into its [`Fit`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Shape {
    /// All of it, inside the box.
    Whole,
    /// Its middle, with the box's own shape: what sticks out is cut off.
    Cover,
}

pub(super) fn decode_with(
    bytes: &[u8],
    fit: Option<Fit>,
    shape: Shape,
) -> Result<DecodedImage, DecodeFailure> {
    if bytes.len() > MAX_INPUT_BYTES {
        return Err(DecodeFailure::TooLarge);
    }
    let format = sniff(bytes).ok_or(DecodeFailure::Unsupported)?;
    catch_unwind(AssertUnwindSafe(|| decode_inner(bytes, format, fit, shape)))
        .unwrap_or(Err(DecodeFailure::Corrupt))
}

fn decode_inner(
    bytes: &[u8],
    format: ImageFormat,
    fit: Option<Fit>,
    shape: Shape,
) -> Result<DecodedImage, DecodeFailure> {
    let cursor = Cursor::new(bytes);
    let (image, animated) = match format {
        ImageFormat::Png => {
            let d = png_decoder(cursor)?;
            let animated = d.is_apng().map_err(fail)?;
            (still(d, animated)?, animated)
        }
        ImageFormat::Jpeg => (
            still(JpegDecoder::new(cursor).map_err(fail)?, false)?,
            false,
        ),
        ImageFormat::Gif => {
            let first = still(gif_decoder(cursor)?, true)?;
            // Only reading a second frame tells an animation from a still.
            let mut again = gif_decoder(Cursor::new(bytes))?;
            limit(&mut again, true)?;
            let animated = matches!(again.into_frames().nth(1), Some(Ok(_)));
            (first, animated)
        }
        ImageFormat::Webp => {
            let d = webp_decoder(cursor)?;
            let animated = d.has_animation();
            (still(d, animated)?, animated)
        }
    };
    Ok(finished(image, format, animated, fit, shape))
}

fn finished(
    image: DynamicImage,
    format: ImageFormat,
    animated: bool,
    fit: Option<Fit>,
    shape: Shape,
) -> DecodedImage {
    let (source_width, source_height) = (image.width(), image.height());
    let image = match (fit, shape) {
        (Some(fit), Shape::Cover) => middle(image, fit),
        _ => image,
    };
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
    emit: impl FnMut(DecodedImage, Duration) -> bool,
) -> Result<usize, DecodeFailure> {
    animate_with(bytes, fit, Shape::Whole, emit)
}

pub(super) fn animate_with(
    bytes: &[u8],
    fit: Fit,
    shape: Shape,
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
                let mut d = animated_png_decoder(cursor)?;
                limit(&mut d, true)?;
                d.apng().map_err(fail)?.into_frames()
            }
            ImageFormat::Gif => {
                let mut d = gif_decoder(cursor)?;
                limit(&mut d, true)?;
                d.into_frames()
            }
            ImageFormat::Webp => {
                let mut d = webp_decoder(cursor)?;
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
            if !emit(finished(image, format, true, Some(fit), shape), shown) {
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

/// The pixels of the largest frame of the animation `bytes`, from its
/// headers; `None` when it is none that [`animate`] takes.
pub(super) fn frame_pixels(bytes: &[u8]) -> Option<u64> {
    let format = sniff(bytes)?;
    catch_unwind(AssertUnwindSafe(|| {
        let cursor = Cursor::new(bytes);
        let (w, h) = match format {
            ImageFormat::Png => animated_png_decoder(cursor).ok()?.dimensions(),
            ImageFormat::Gif => return largest_gif_frame(bytes).ok(),
            ImageFormat::Webp => webp_decoder(cursor).ok()?.dimensions(),
            ImageFormat::Jpeg => return None,
        };
        Some(u64::from(w) * u64::from(h))
    }))
    .ok()?
}

fn limits(max_alloc: u64) -> image::Limits {
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(max_alloc);
    limits
}

/// The only way to a PNG decoder: its limits are given as it is built, so
/// they cover the header too.
fn png_decoder(cursor: Cursor<&[u8]>) -> Result<PngDecoder<Cursor<&[u8]>>, DecodeFailure> {
    PngDecoder::with_limits(cursor, limits(MAX_METADATA_BYTES)).map_err(fail)
}

fn animated_png_decoder(cursor: Cursor<&[u8]>) -> Result<PngDecoder<Cursor<&[u8]>>, DecodeFailure> {
    let mut decoder = png_decoder(cursor)?;
    let profile = decoder.icc_profile().map_err(fail)?;
    if profile.is_some_and(|p| p.len() > MAX_ANIMATION_PROFILE_BYTES) {
        return Err(DecodeFailure::TooLarge);
    }
    Ok(decoder)
}

/// The only way to a GIF decoder, see [`largest_gif_frame`].
#[expect(
    clippy::disallowed_methods,
    reason = "the sizes are checked just before (IMG-3)"
)]
fn gif_decoder(cursor: Cursor<&[u8]>) -> Result<GifDecoder<Cursor<&[u8]>>, DecodeFailure> {
    largest_gif_frame(cursor.get_ref())?;
    GifDecoder::new(cursor).map_err(fail)
}

/// The pixels of the largest frame of a GIF, or of its canvas if that is
/// larger. A frame states a size of its own, which may be larger than the
/// canvas: what sticks out is not shown, but it is decoded, so every frame
/// that is played has to be within the limits.
fn largest_gif_frame(bytes: &[u8]) -> Result<u64, DecodeFailure> {
    let mut options = gif::DecodeOptions::new();
    options.skip_frame_decoding(true);
    let mut headers = options
        .read_info(bytes)
        .map_err(|_| DecodeFailure::Corrupt)?;
    let mut largest = u64::from(headers.width()) * u64::from(headers.height());
    for _ in 0..MAX_FRAMES {
        // The animation ends where the file is damaged.
        let Ok(Some(frame)) = headers.next_frame_info() else {
            break;
        };
        let (w, h) = (u32::from(frame.width), u32::from(frame.height));
        let pixels = u64::from(w) * u64::from(h);
        if w > MAX_SIDE || h > MAX_SIDE || pixels > MAX_FRAME_PIXELS {
            return Err(DecodeFailure::TooLarge);
        }
        largest = largest.max(pixels);
    }
    Ok(largest)
}

/// The only way to a WebP decoder, see [`webp_frames_agree`].
#[expect(
    clippy::disallowed_methods,
    reason = "the sizes are checked just before (IMG-3)"
)]
fn webp_decoder(cursor: Cursor<&[u8]>) -> Result<WebPDecoder<Cursor<&[u8]>>, DecodeFailure> {
    if !webp_frames_agree(cursor.get_ref()) {
        return Err(DecodeFailure::Corrupt);
    }
    WebPDecoder::new(cursor).map_err(fail)
}

/// A part of a WebP.
struct Chunk<'a> {
    name: &'a [u8],
    /// Cut off where the file ends.
    data: &'a [u8],
    /// Whether the decoder would make room for more than the file holds: it
    /// reads metadata in one piece, by the size that is stated.
    too_long: bool,
    /// Where the next one starts.
    next: usize,
}

/// The chunk at `at`.
fn chunk(bytes: &[u8], at: usize) -> Option<Chunk<'_>> {
    let header = bytes.get(at..at.checked_add(8)?)?;
    let (name, size) = header.split_at(4);
    let size = u32::from_le_bytes(size.try_into().ok()?) as usize;
    let start = at + 8;
    let data = &bytes[start..start.saturating_add(size).min(bytes.len())];
    Some(Chunk {
        name,
        data,
        too_long: data.len() < size && matches!(name, b"ICCP" | b"EXIF" | b"XMP "),
        next: start.saturating_add(size).saturating_add(size & 1),
    })
}

/// A 24-bit little-endian size stored less one.
fn size24(bytes: &[u8]) -> u32 {
    u32::from_le_bytes([bytes[0], bytes[1], bytes[2], 0]) + 1
}

/// The size a VP8 or VP8L bitstream states for itself.
fn bitstream_size(name: &[u8], data: &[u8]) -> Option<(u32, u32)> {
    if name == b"VP8 " {
        let d = data.get(6..10)?;
        let side = |lo, hi| u32::from(u16::from_le_bytes([lo, hi]) & 0x3FFF);
        Some((side(d[0], d[1]), side(d[2], d[3])))
    } else {
        let bits = u32::from_le_bytes(data.get(1..5)?.try_into().ok()?);
        Some(((bits & 0x3FFF) + 1, ((bits >> 14) & 0x3FFF) + 1))
    }
}

/// Whether every bitstream of a WebP has the size its container declares,
/// which is the size the limits are checked against, and its metadata is
/// whole. Only the extended form (`VP8X`) declares a size apart from the
/// bitstream, and has metadata.
fn webp_frames_agree(bytes: &[u8]) -> bool {
    let Some(first) = chunk(bytes, 12).filter(|c| c.name == b"VP8X") else {
        return true;
    };
    let Some(sides) = first.data.get(4..10) else {
        return false;
    };
    let canvas = (size24(&sides[..3]), size24(&sides[3..]));
    let mut at = first.next;
    while let Some(Chunk {
        name,
        data,
        too_long,
        next,
    }) = chunk(bytes, at)
    {
        match name {
            _ if too_long => return false,
            b"VP8 " | b"VP8L" if bitstream_size(name, data) != Some(canvas) => return false,
            // A whole frame always has an even length.
            b"ANMF" if data.len() % 2 != 0 || !anmf_agrees(data) => return false,
            _ => {}
        }
        at = next;
    }
    true
}

/// [`webp_frames_agree`] for one animation frame: a bitstream, or alpha and
/// then a lossy bitstream. What follows them may be metadata.
fn anmf_agrees(data: &[u8]) -> bool {
    let Some(sides) = data.get(6..12) else {
        return false;
    };
    let frame = (size24(&sides[..3]), size24(&sides[3..]));
    let Some(mut picture) = chunk(data, 16) else {
        return false;
    };
    if picture.name == b"ALPH" {
        match chunk(data, picture.next).filter(|c| c.name == b"VP8 ") {
            Some(lossy) => picture = lossy,
            None => return false,
        }
    }
    let mut at = picture.next;
    while let Some(rest) = chunk(data, at) {
        if rest.too_long {
            return false;
        }
        at = rest.next;
    }
    matches!(picture.name, b"VP8 " | b"VP8L")
        && bitstream_size(picture.name, picture.data) == Some(frame)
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
    decoder.set_limits(limits(MAX_DECODED_BYTES)).map_err(fail)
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

/// The middle of `image` with the aspect ratio of `fit`.
fn middle(image: DynamicImage, fit: Fit) -> DynamicImage {
    let (w, h) = (image.width(), image.height());
    if fit.width == 0 || fit.height == 0 {
        return image;
    }
    let (cw, ch) = fit_size(
        fit.width,
        fit.height,
        Fit {
            width: w,
            height: h,
        },
    );
    if (cw, ch) == (w, h) {
        return image;
    }
    image.crop_imm((w - cw) / 2, (h - ch) / 2, cw, ch)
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

    /// A 4 x 2 GIF of one-colour `frames`: left, top, width and height. The
    /// pixels of large ones are left out.
    fn gif_of(frames: &[(u16, u16, u16, u16)]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut e = gif::Encoder::new(&mut out, 4, 2, &[0, 0, 0, 255, 0, 0]).unwrap();
        for &(left, top, width, height) in frames {
            let (w, h) = (width.min(8), height.min(8));
            let pixels = vec![1; usize::from(w * h)];
            let mut frame = gif::Frame::from_indexed_pixels(w, h, pixels, None);
            frame.make_lzw_pre_encoded();
            (frame.left, frame.top, frame.delay) = (left, top, 5);
            (frame.width, frame.height) = (width, height);
            e.write_lzw_pre_encoded_frame(&frame).unwrap();
        }
        drop(e);
        out
    }

    #[test]
    fn a_gif_frame_over_the_limits_is_refused_whatever_the_canvas_is() {
        let fit = Fit {
            width: 4,
            height: 4,
        };
        for large in [(0, 0, 4_001, 4_000), (0, 0, 16_385, 1)] {
            for frames in [vec![large], vec![(0, 0, 4, 2), (0, 0, 4, 2), large]] {
                let bytes = gif_of(&frames);
                assert_eq!(frame_pixels(&bytes), None);
                assert_eq!(decode(&bytes, None), Err(DecodeFailure::TooLarge));
                assert_eq!(
                    animate(&bytes, fit, |_, _| true),
                    Err(DecodeFailure::TooLarge)
                );
            }
        }
    }

    /// Such files exist, and browsers show them.
    #[test]
    fn a_gif_frame_may_stick_out_and_counts_with_its_own_size() {
        let fit = Fit {
            width: 4,
            height: 4,
        };
        let bytes = gif_of(&[(0, 0, 4, 2), (1, 0, 5, 3), (9, 9, 2, 2)]);
        assert_eq!(frame_pixels(&bytes), Some(15));
        let still = decode(&bytes, None).unwrap();
        assert_eq!((still.width(), still.height()), (4, 2));
        assert!(still.animated);
        let frames = animate(&bytes, fit, |f, _| (f.width(), f.height()) == (4, 2));
        assert_eq!(frames, Ok(3));
        assert_eq!(frame_pixels(&gif_of(&[(0, 0, 1, 1)])), Some(8));
    }

    fn riff(chunks: &[Vec<u8>]) -> Vec<u8> {
        let body = chunks.concat();
        let mut out = b"RIFF".to_vec();
        out.extend((body.len() as u32 + 4).to_le_bytes());
        out.extend(b"WEBP");
        out.extend(body);
        out
    }

    fn riff_chunk(name: &[u8; 4], data: &[u8]) -> Vec<u8> {
        let mut out = name.to_vec();
        out.extend((data.len() as u32).to_le_bytes());
        out.extend(data);
        if data.len() % 2 == 1 {
            out.push(0);
        }
        out
    }

    fn sides(width: u32, height: u32) -> Vec<u8> {
        [
            &(width - 1).to_le_bytes()[..3],
            &(height - 1).to_le_bytes()[..3],
        ]
        .concat()
    }

    fn vp8x(flags: u8, width: u32, height: u32) -> Vec<u8> {
        let data = [vec![flags, 0, 0, 0], sides(width, height)].concat();
        riff_chunk(b"VP8X", &data)
    }

    /// The `VP8L` chunk of a red square.
    fn lossless(side: u32) -> Vec<u8> {
        encoded(ImageFormat::Webp, &red(side, side))[12..].to_vec()
    }

    /// The start of a lossy key frame stating `width` x `height`.
    fn lossy(width: u16, height: u16) -> Vec<u8> {
        let mut data = vec![0x10, 0, 0, 0x9d, 0x01, 0x2a];
        data.extend(width.to_le_bytes());
        data.extend(height.to_le_bytes());
        riff_chunk(b"VP8 ", &data)
    }

    fn anmf(width: u32, height: u32, bitstream: &[u8]) -> Vec<u8> {
        let mut data = [vec![0; 6], sides(width, height), vec![100, 0, 0, 0]].concat();
        data.extend(bitstream);
        riff_chunk(b"ANMF", &data)
    }

    fn animated_webp(frames: &[Vec<u8>]) -> Vec<u8> {
        let mut chunks = vec![vp8x(0x02, 4, 4), riff_chunk(b"ANIM", &[0; 6])];
        chunks.extend_from_slice(frames);
        riff(&chunks)
    }

    #[test]
    fn a_webp_whose_frames_have_their_declared_size_decodes() {
        let still = riff(&[vp8x(0, 4, 4), lossless(4)]);
        assert_eq!(decode(&still, None).unwrap().width(), 4);
        let frames = animated_webp(&[anmf(4, 4, &lossless(4)), anmf(4, 4, &lossless(4))]);
        assert!(decode(&frames, None).unwrap().animated);
        assert_eq!(
            animate(
                &frames,
                Fit {
                    width: 4,
                    height: 4
                },
                |_, _| true
            ),
            Ok(2)
        );
        assert_eq!(frame_pixels(&frames), Some(16));
    }

    #[test]
    fn a_webp_frame_of_another_size_than_declared_is_refused() {
        let cases = [
            riff(&[vp8x(0, 4, 4), lossy(16_383, 16_383)]),
            riff(&[vp8x(0, 10, 10), lossless(4)]),
            animated_webp(&[anmf(4, 4, &lossy(16_383, 16_383))]),
            animated_webp(&[anmf(4, 4, &[lossless(4), vec![0]].concat())]),
            riff(&[riff_chunk(b"VP8X", &[0; 6]), lossless(4)]),
            animated_webp(&[anmf(4, 4, &lossless(4)), anmf(2, 2, &lossless(4))]),
            animated_webp(&[anmf(
                4,
                4,
                &[riff_chunk(b"ALPH", &[0]), lossy(16_383, 16_383)].concat(),
            )]),
            animated_webp(&[anmf(
                4,
                4,
                &[riff_chunk(b"ALPH", &[0]), riff_chunk(b"abcd", &[0])].concat(),
            )]),
        ];
        for bytes in cases {
            assert!(!webp_frames_agree(&bytes));
            assert_eq!(decode(&bytes, None), Err(DecodeFailure::Corrupt));
            assert_eq!(frame_pixels(&bytes), None);
            assert_eq!(
                animate(
                    &bytes,
                    Fit {
                        width: 4,
                        height: 4
                    },
                    |_, _| true
                ),
                Err(DecodeFailure::Corrupt)
            );
        }
    }

    #[test]
    fn webp_metadata_that_goes_on_after_the_end_of_the_file_is_refused() {
        let fit = Fit {
            width: 4,
            height: 4,
        };
        let long = |name: &[u8; 4]| [name.as_slice(), &0xFFFF_FFFE_u32.to_le_bytes()].concat();
        let cases = [
            riff(&[vp8x(0x08, 4, 4), lossless(4), long(b"EXIF")]),
            riff(&[vp8x(0x04, 4, 4), lossless(4), long(b"XMP ")]),
            riff(&[vp8x(0x20, 4, 4), long(b"ICCP"), lossless(4)]),
            animated_webp(&[anmf(4, 4, &[lossless(4), long(b"EXIF")].concat())]),
        ];
        for bytes in cases {
            assert!(!webp_frames_agree(&bytes));
            assert_eq!(decode(&bytes, None), Err(DecodeFailure::Corrupt));
            assert_eq!(frame_pixels(&bytes), None);
            assert_eq!(
                animate(&bytes, fit, |_, _| true),
                Err(DecodeFailure::Corrupt)
            );
        }
    }

    /// Whole metadata is fine, also with its padding byte left out, and so is
    /// something else after the end. A file cut short plays up to the cut.
    #[test]
    fn a_webp_with_metadata_or_a_cut_off_end_decodes() {
        let exif = riff_chunk(b"EXIF", &[0; 3]);
        let mut whole = riff(&[vp8x(0x08, 4, 4), lossless(4), exif.clone()]);
        whole.pop();
        assert_eq!(decode(&whole, None).unwrap().width(), 4);
        whole.extend(b"\0another file");
        assert_eq!(decode(&whole, None).unwrap().width(), 4);
        let frame = anmf(4, 4, &[lossless(4), exif].concat());
        assert!(decode(&animated_webp(&[frame]), None).is_ok());
        let cut = animated_webp(&[anmf(4, 4, &lossless(4)), anmf(4, 4, &lossless(4))]);
        assert!(decode(&cut[..cut.len() - 2], None).is_ok());
    }

    /// Edge case: the alpha of the first frame holds what looks like a chunk.
    #[test]
    fn what_is_inside_a_webp_chunk_is_no_chunk_of_its_own() {
        let alpha = [b"EXIF".as_slice(), &0xFFFF_FFFE_u32.to_le_bytes()].concat();
        let picture = [riff_chunk(b"ALPH", &alpha), lossy(4, 4)].concat();
        let webp = animated_webp(&[anmf(4, 4, &picture)]);
        let mut decoder = webp_decoder(Cursor::new(&webp)).unwrap();
        assert_eq!(decoder.exif_metadata().unwrap(), None);
    }

    #[test]
    fn png_metadata_over_its_limit_is_not_unpacked() {
        let profile_of = |len: usize| {
            let mut out = Vec::new();
            let mut encoder = PngEncoder::new(&mut out);
            encoder.set_icc_profile(vec![0; len]).unwrap();
            encoder
                .write_image(red(2, 2).as_raw(), 2, 2, ExtendedColorType::Rgba8)
                .unwrap();
            assert!(out.len() < 1024 * 1024);
            let mut decoder = png_decoder(Cursor::new(out.as_slice())).unwrap();
            let kept = decoder.icc_profile().unwrap().map(|p| p.len());
            assert_eq!(decode(&out, None).unwrap().width(), 2);
            kept
        };
        assert_eq!(profile_of(1024), Some(1024));
        assert_eq!(profile_of(MAX_METADATA_BYTES as usize + 1), None);
    }

    #[test]
    fn an_animation_does_not_keep_a_large_colour_profile() {
        let png = |profile: usize| {
            let mut out = Vec::new();
            let mut encoder = PngEncoder::new(&mut out);
            encoder.set_icc_profile(vec![0; profile]).unwrap();
            encoder
                .write_image(red(2, 2).as_raw(), 2, 2, ExtendedColorType::Rgba8)
                .unwrap();
            out
        };
        assert_eq!(frame_pixels(&png(MAX_ANIMATION_PROFILE_BYTES)), Some(4));
        let large = png(MAX_ANIMATION_PROFILE_BYTES + 1);
        assert_eq!(frame_pixels(&large), None);
        let fit = Fit {
            width: 2,
            height: 2,
        };
        assert_eq!(
            animate(&large, fit, |_, _| true),
            Err(DecodeFailure::TooLarge)
        );
        assert_eq!(decode(&large, None).unwrap().width(), 2);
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
