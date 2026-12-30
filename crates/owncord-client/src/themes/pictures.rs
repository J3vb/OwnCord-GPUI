//! The background picture of a theme: what the user picks is decoded, made
//! smaller and written again as a JPEG of our own, so the file it came from
//! may go and nothing but pixels is kept.
//!
//! Limits as the current client's (J3vb/OwnCord
//! `Client/src/features/custom-themes/themeBackground.ts`).

use std::path::Path;

use owncord_persist::{PersistError, ThemePictureDir, read_capped};

use crate::images::{DecodeFailure, DecodedImage, Fit, ImageFormat, decode, sniff};

/// Largest file picked, in megabytes.
pub const MAX_PICTURE_MB: u64 = 15;
/// The longest side kept, px.
const SIDE: u32 = 2560;
/// The longest side of a blurred one: there is nothing sharp left to show,
/// and the blur takes a quarter of the time.
const BLURRED_SIDE: u32 = 1280;

/// Why a picture was not taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum PictureError {
    /// Not a PNG, JPEG or WebP.
    #[error("not a picture this app takes")]
    Kind,
    /// Over [`MAX_PICTURE_MB`], or too many pixels.
    #[error("the picture is too big")]
    TooBig,
    /// It could not be read, or copied.
    #[error("the picture could not be read")]
    Unreadable,
}

/// The pictures of the user's themes. Every call reads or writes files:
/// never on the UI thread.
#[derive(Debug, Clone)]
pub struct ThemePictures {
    dir: ThemePictureDir,
}

fn square(side: u32) -> Fit {
    Fit {
        width: side,
        height: side,
    }
}

impl ThemePictures {
    /// The pictures in `dir`.
    #[must_use]
    pub fn new(dir: ThemePictureDir) -> Self {
        Self { dir }
    }

    /// Copies the picture `source` in and answers its name.
    ///
    /// # Errors
    ///
    /// [`PictureError`].
    pub fn add(&self, source: &Path) -> Result<String, PictureError> {
        let bytes = match read_capped(source, MAX_PICTURE_MB * 1024 * 1024) {
            Ok(Some(bytes)) => bytes,
            Err(PersistError::TooLarge { .. }) => return Err(PictureError::TooBig),
            Ok(None) | Err(_) => return Err(PictureError::Unreadable),
        };
        if matches!(sniff(&bytes), None | Some(ImageFormat::Gif)) {
            return Err(PictureError::Kind);
        }
        let image = decode(&bytes, Some(square(SIDE))).map_err(|e| match e {
            DecodeFailure::TooLarge => PictureError::TooBig,
            DecodeFailure::Unsupported => PictureError::Kind,
            DecodeFailure::Corrupt => PictureError::Unreadable,
        })?;
        let copy = image.to_jpeg().ok_or(PictureError::Unreadable)?;
        let id = uuid::Uuid::new_v4().to_string();
        self.dir.save(&id, &copy).map_err(|e| {
            tracing::warn!(error = %e, "theme picture not saved");
            PictureError::Unreadable
        })?;
        Ok(id)
    }

    /// The picture `file`, blurred by `blur` px; `None` when it is gone.
    #[must_use]
    pub fn load(&self, file: &str, blur: u8) -> Option<DecodedImage> {
        let side = if blur == 0 { SIDE } else { BLURRED_SIDE };
        let image = decode(&self.dir.load(file)?, Some(square(side))).ok()?;
        Some(image.blurred(blur))
    }

    /// Deletes the pictures that are not in `files`.
    pub fn keep_only(&self, files: &[String]) {
        self.dir.keep_only(files);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::images::encode_png;

    /// A picture, red on the left and see-through on the right.
    fn png(width: u32, height: u32) -> Vec<u8> {
        let px: Vec<u8> = (0..width * height)
            .flat_map(|i| {
                if i % width < width / 2 {
                    [0, 0, 255, 255]
                } else {
                    [255, 255, 255, 0]
                }
            })
            .collect();
        encode_png(width, height, &px).unwrap()
    }

    #[test]
    fn a_picked_picture_is_copied_smaller_and_blurred() {
        let root = crate::test_support::Scratch::new();
        let pictures = ThemePictures::new(ThemePictureDir::new(root.path().join("themes")));
        let source = root.path().join("wall.png");
        std::fs::write(&source, png(3000, 300)).unwrap();
        let id = pictures.add(&source).unwrap();
        std::fs::remove_file(&source).unwrap();

        let sharp = pictures.load(&id, 0).unwrap();
        assert_eq!((sharp.width(), sharp.height()), (SIDE, SIDE / 10));
        assert_eq!(sharp.format, ImageFormat::Jpeg);
        let at = |image: &DecodedImage, x: usize| {
            let start = x * 4;
            <[u8; 4]>::try_from(&image.bgra()[start..start + 4]).unwrap()
        };
        assert!(at(&sharp, 100)[2] > 240, "red");
        assert!(at(&sharp, 2400).iter().take(3).all(|v| *v < 12), "black");
        let soft = pictures.load(&id, 20).unwrap();
        assert_eq!(soft.width(), BLURRED_SIDE);
        let edge = at(&soft, 640)[2];
        assert!((40..220).contains(&edge), "{edge}");
        pictures.keep_only(&[]);
        assert!(pictures.load(&id, 0).is_none());
    }

    #[test]
    fn what_is_no_picture_is_refused() {
        let root = crate::test_support::Scratch::new();
        let pictures = ThemePictures::new(ThemePictureDir::new(root.path().join("themes")));
        let add = |bytes: &[u8]| {
            let source = root.path().join("in");
            std::fs::write(&source, bytes).unwrap();
            pictures.add(&source)
        };
        assert_eq!(add(b"GIF89a"), Err(PictureError::Kind));
        assert_eq!(add(b"hello"), Err(PictureError::Kind));
        assert_eq!(add(&png(8, 8)[..40]), Err(PictureError::Unreadable));
        assert_eq!(
            pictures.add(&root.path().join("gone")),
            Err(PictureError::Unreadable)
        );
        let most = usize::try_from(MAX_PICTURE_MB * 1024 * 1024).unwrap();
        assert_eq!(add(&vec![0; most + 1]), Err(PictureError::TooBig));
    }
}
