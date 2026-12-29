//! A picture somebody chose for their profile, a banner or a group icon:
//! read and checked under the limits of [`decode`], cut to the chosen part,
//! and made small enough for its place (D-311).
//!
//! Limits ported from the current client (J3vb/OwnCord,
//! `Client/src/features/settings/AccountProfile.ts` and
//! `Client/src/lib/net/api/users.ts`) and its server.

use std::io::Read as _;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::sync::Arc;

use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::PngEncoder;
use image::imageops::FilterType;
use image::{DynamicImage, ExtendedColorType, ImageEncoder as _, RgbImage};
use owncord_transport::PicturePlace;

use super::decode::{DecodeFailure, DecodedImage, Fit, ImageFormat, MAX_INPUT_BYTES, decode};
use super::photo;

/// The box the picture to cut is shown in, in device pixels.
const STAGE: Fit = Fit {
    width: 1280,
    height: 1280,
};

/// How well a cut photo keeps its detail, of 100.
const JPEG_QUALITY: u8 = 90;

/// What a place takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PictureRules {
    /// The size a cut picture is sent at, at most; also its shape.
    pub size: Fit,
    /// The most bytes the server takes.
    pub max_bytes: usize,
    /// The largest moving picture the place takes, which is sent as it is;
    /// `None` where only the first frame would show.
    pub moving: Option<Fit>,
}

impl PictureRules {
    /// The rules of `place`.
    pub fn of(place: PicturePlace) -> Self {
        let square = Fit {
            width: 512,
            height: 512,
        };
        match place {
            PicturePlace::Avatar => Self {
                size: square,
                max_bytes: 2 * 1024 * 1024,
                moving: Some(Fit {
                    width: 1024,
                    height: 1024,
                }),
            },
            PicturePlace::Banner => Self {
                size: Fit {
                    width: 1200,
                    height: 480,
                },
                max_bytes: 4 * 1024 * 1024,
                moving: Some(Fit {
                    width: 1920,
                    height: 960,
                }),
            },
            PicturePlace::GroupIcon(_) => Self {
                size: square,
                max_bytes: 1024 * 1024,
                moving: None,
            },
        }
    }
}

/// Why a chosen file is no picture for its place.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum PictureProblem {
    /// The file could not be read.
    #[error("the file could not be read")]
    Unreadable,
    /// Not a PNG, JPEG, WebP or GIF picture, or a damaged one.
    #[error("not a picture this client opens")]
    NotAPicture,
    /// Over the limits of [`decode`].
    #[error("the picture is too large")]
    TooLarge,
    /// A moving picture over the place's own limits. It is not cut, so it
    /// has to fit as it is.
    #[error("the moving picture is too large")]
    MovingTooLarge {
        /// The largest size the place takes.
        size: Fit,
        /// The most bytes the place takes.
        max_bytes: usize,
    },
}

impl From<DecodeFailure> for PictureProblem {
    fn from(e: DecodeFailure) -> Self {
        match e {
            DecodeFailure::TooLarge => Self::TooLarge,
            DecodeFailure::Unsupported | DecodeFailure::Corrupt => Self::NotAPicture,
        }
    }
}

/// A chosen file, checked.
#[derive(Debug, Clone)]
pub enum ChosenPicture {
    /// A still picture, to be cut with [`CutPicture::cut`].
    Still(CutPicture),
    /// A moving picture that fits, sent as it is but for the data that
    /// [`photo`] takes out: these are its bytes.
    Moving(Arc<[u8]>),
}

/// A still picture and what it is shown as while its part is chosen.
#[derive(Clone)]
pub struct CutPicture {
    bytes: Arc<[u8]>,
    /// The whole picture, scaled down for the screen.
    pub shown: DecodedImage,
}

impl std::fmt::Debug for CutPicture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CutPicture")
            .field("bytes", &self.bytes.len())
            .field("shown", &self.shown)
            .finish()
    }
}

/// The part of a picture that is kept, in shares of its width and height.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Part {
    /// Where it starts from the left, 0 to 1.
    pub left: f32,
    /// Where it starts from the top, 0 to 1.
    pub top: f32,
    /// Its width, 0 to 1.
    pub width: f32,
    /// Its height, 0 to 1.
    pub height: f32,
}

impl ChosenPicture {
    /// Reads and checks the picture at `path`. Reads and decodes in place:
    /// call it off the UI thread.
    ///
    /// # Errors
    ///
    /// [`PictureProblem`]; nothing was sent.
    pub fn read(path: &Path, rules: PictureRules) -> Result<Self, PictureProblem> {
        // Asked before opening: opening a pipe waits for its writer.
        let meta = std::fs::metadata(path).map_err(|_| PictureProblem::Unreadable)?;
        if !meta.is_file() {
            return Err(PictureProblem::Unreadable);
        }
        let mut bytes = Vec::new();
        std::fs::File::open(path)
            .and_then(|f| f.take(MAX_INPUT_BYTES as u64 + 1).read_to_end(&mut bytes))
            .map_err(|_| PictureProblem::Unreadable)?;
        Self::check(bytes.into(), rules)
    }

    /// Checks the picture `bytes`, as [`ChosenPicture::read`].
    ///
    /// # Errors
    ///
    /// [`PictureProblem`].
    pub fn check(bytes: Arc<[u8]>, rules: PictureRules) -> Result<Self, PictureProblem> {
        let shown = decode(&bytes, Some(STAGE))?;
        if let Some(size) = rules.moving.filter(|_| shown.animated) {
            let fits = shown.source_width <= size.width
                && shown.source_height <= size.height
                && bytes.len() <= rules.max_bytes;
            return if fits {
                Ok(Self::Moving(
                    photo::cleaned(&bytes).map_or(bytes, Arc::from),
                ))
            } else {
                Err(PictureProblem::MovingTooLarge {
                    size,
                    max_bytes: rules.max_bytes,
                })
            };
        }
        Ok(Self::Still(CutPicture { bytes, shown }))
    }
}

impl CutPicture {
    /// The `part` of the picture as a file for the place of `rules`: scaled
    /// down to its size, never up, without anything else the file held (a
    /// photo says where it was taken). Works in place: call it off the UI
    /// thread.
    ///
    /// # Errors
    ///
    /// [`PictureProblem`] when it does not decode in full.
    pub fn cut(&self, part: Part, rules: PictureRules) -> Result<Arc<[u8]>, PictureProblem> {
        let whole = decode(&self.bytes, None)?;
        let photo = whole.format == ImageFormat::Jpeg;
        catch_unwind(AssertUnwindSafe(|| cut(whole, photo, part, rules)))
            .ok()
            .flatten()
            .ok_or(PictureProblem::NotAPicture)
    }
}

fn cut(whole: DecodedImage, photo: bool, part: Part, rules: PictureRules) -> Option<Arc<[u8]>> {
    let (w, h) = (whole.width(), whole.height());
    let (left, width) = span(part.left, part.width, w);
    let (top, height) = span(part.top, part.height, h);
    let kept = DynamicImage::ImageRgba8(whole.into_rgba()).crop_imm(left, top, width, height);
    // The shape is the place's own, whatever rounding made of the part.
    let mut size = rules.size;
    if width < size.width || height < size.height {
        let by_width =
            u64::from(width) * u64::from(size.height) <= u64::from(height) * u64::from(size.width);
        size = if by_width {
            Fit {
                width,
                height: share(width, size.height, size.width),
            }
        } else {
            Fit {
                width: share(height, size.width, size.height),
                height,
            }
        };
    }
    loop {
        let small = kept.resize_exact(size.width, size.height, FilterType::Triangle);
        let file = encode(small, photo)?;
        if file.len() <= rules.max_bytes {
            return Some(file.into());
        }
        // Noise that does not compress: smaller until it fits.
        if size.width <= 64 {
            return None;
        }
        size = Fit {
            width: size.width / 4 * 3,
            height: size.height / 4 * 3,
        };
    }
}

/// `n * times / of`, at least 1.
fn share(n: u32, times: u32, of: u32) -> u32 {
    let n = u64::from(n) * u64::from(times) / u64::from(of.max(1));
    u32::try_from(n).unwrap_or(u32::MAX).max(1)
}

/// The pixels from `from` on, `length` long, both shares of `side`: at least
/// one, all inside.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a share of a side under 16,384, not negative"
)]
fn span(from: f32, length: f32, side: u32) -> (u32, u32) {
    let of_side = |share: f32| (f64::from(share.clamp(0., 1.)) * f64::from(side)).round() as u32;
    let start = of_side(from).min(side - 1);
    (start, of_side(length).clamp(1, side - start))
}

fn encode(image: DynamicImage, photo: bool) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let (width, height) = (image.width(), image.height());
    if photo {
        let pixels: RgbImage = image.into_rgb8();
        JpegEncoder::new_with_quality(&mut out, JPEG_QUALITY)
            .write_image(&pixels, width, height, ExtendedColorType::Rgb8)
            .ok()?;
    } else {
        PngEncoder::new(&mut out)
            .write_image(&image.into_rgba8(), width, height, ExtendedColorType::Rgba8)
            .ok()?;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::codecs::gif::GifEncoder;
    use image::{Frame, Rgba, RgbaImage};

    const AVATAR: PicturePlace = PicturePlace::Avatar;

    /// Red on the left half, blue on the right.
    fn halves(w: u32, h: u32) -> RgbaImage {
        RgbaImage::from_fn(w, h, |x, _| {
            Rgba(if x < w / 2 {
                [255, 0, 0, 255]
            } else {
                [0, 0, 255, 255]
            })
        })
    }

    fn png(image: &RgbaImage) -> Arc<[u8]> {
        let mut out = Vec::new();
        PngEncoder::new(&mut out)
            .write_image(
                image,
                image.width(),
                image.height(),
                ExtendedColorType::Rgba8,
            )
            .unwrap();
        out.into()
    }

    fn gif(w: u32, h: u32, frames: usize) -> Arc<[u8]> {
        let mut out = Vec::new();
        {
            let mut e = GifEncoder::new(&mut out);
            for _ in 0..frames {
                e.encode_frame(Frame::new(halves(w, h))).unwrap();
            }
        }
        out.into()
    }

    fn still(bytes: Arc<[u8]>, place: PicturePlace) -> CutPicture {
        match ChosenPicture::check(bytes, PictureRules::of(place)).unwrap() {
            ChosenPicture::Still(p) => p,
            ChosenPicture::Moving(_) => panic!("a still picture was taken for a moving one"),
        }
    }

    fn part(left: f32, top: f32, width: f32, height: f32) -> Part {
        Part {
            left,
            top,
            width,
            height,
        }
    }

    #[test]
    fn the_chosen_part_is_sent_at_the_size_of_its_place() {
        let picture = still(png(&halves(2000, 1000)), AVATAR);
        let file = picture
            .cut(part(0.5, 0., 0.5, 1.), PictureRules::of(AVATAR))
            .unwrap();
        let got = decode(&file, None).unwrap();
        assert_eq!((got.width(), got.height()), (512, 512));
        assert_eq!(got.format, ImageFormat::Png);
        // BGRA: only the blue half is left.
        assert!(
            got.bgra()
                .as_chunks::<4>()
                .0
                .iter()
                .all(|p| p[0] == 255 && p[2] == 0)
        );
    }

    #[test]
    fn a_small_picture_keeps_its_size_and_takes_the_shape() {
        let picture = still(png(&halves(100, 80)), PicturePlace::Banner);
        let rules = PictureRules::of(PicturePlace::Banner);
        let file = picture.cut(part(0., 0.25, 1., 0.5), rules).unwrap();
        let got = decode(&file, None).unwrap();
        assert_eq!((got.width(), got.height()), (100, 40));
    }

    #[test]
    fn a_part_outside_the_picture_is_kept_inside() {
        let picture = still(png(&halves(40, 40)), AVATAR);
        for p in [part(1., 1., 1., 1.), part(-1., f32::NAN, 9., 0.)] {
            assert!(picture.cut(p, PictureRules::of(AVATAR)).is_ok());
        }
    }

    #[test]
    fn a_picture_that_does_not_compress_is_made_smaller() {
        let mut n = 1u32;
        let noise = RgbaImage::from_fn(512, 512, |_, _| {
            let mut next = || {
                n = n.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                n.to_be_bytes()[0]
            };
            Rgba([next(), next(), next(), next()])
        });
        let rules = PictureRules {
            max_bytes: 700 * 1024,
            ..PictureRules::of(PicturePlace::GroupIcon(1))
        };
        let picture = still(png(&noise), PicturePlace::GroupIcon(1));
        let file = picture.cut(part(0., 0., 1., 1.), rules).unwrap();
        assert!(file.len() <= rules.max_bytes);
        assert_eq!(decode(&file, None).unwrap().width(), 384);
    }

    #[test]
    fn a_moving_picture_goes_as_it_is_or_not_at_all() {
        let bytes = gif(20, 20, 2);
        let rules = PictureRules::of(AVATAR);
        match ChosenPicture::check(Arc::clone(&bytes), rules).unwrap() {
            ChosenPicture::Moving(sent) => assert_eq!(sent, bytes),
            ChosenPicture::Still(_) => panic!("it moves"),
        }
        let small = PictureRules {
            moving: Some(Fit {
                width: 10,
                height: 10,
            }),
            ..rules
        };
        assert!(matches!(
            ChosenPicture::check(bytes, small),
            Err(PictureProblem::MovingTooLarge { .. })
        ));
        // One frame does not move, and a group icon shows the first one.
        still(gif(20, 20, 1), AVATAR);
        let icon = still(gif(20, 20, 2), PicturePlace::GroupIcon(1));
        let rules = PictureRules::of(PicturePlace::GroupIcon(1));
        let file = icon.cut(part(0., 0., 1., 1.), rules).unwrap();
        assert_eq!(decode(&file, None).unwrap().format, ImageFormat::Png);
    }

    #[test]
    fn what_is_no_picture_says_so() {
        let rules = PictureRules::of(AVATAR);
        assert!(matches!(
            ChosenPicture::check(Arc::from(*b"hello"), rules),
            Err(PictureProblem::NotAPicture)
        ));
        let missing = std::env::temp_dir().join("oc-no-such-picture.png");
        assert!(matches!(
            ChosenPicture::read(&missing, rules),
            Err(PictureProblem::Unreadable)
        ));
        assert!(matches!(
            ChosenPicture::read(&std::env::temp_dir(), rules),
            Err(PictureProblem::Unreadable)
        ));
    }
}
