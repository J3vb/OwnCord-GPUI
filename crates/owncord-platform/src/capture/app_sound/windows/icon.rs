//! The icon in a program file.

use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, DeleteObject, GetDC, GetDIBits,
    GetObjectW, HBITMAP, ReleaseDC,
};
use windows::Win32::UI::Shell::ExtractIconExW;
use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, GetIconInfo, HICON, ICONINFO};
use windows::core::HSTRING;

use crate::com::size;

use super::super::Icon;
use super::super::rules::icon_pixels;

/// Icons larger than this are not taken.
const LARGEST: i32 = 256;

struct Handle(HICON);

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: made for us, and ended only here.
        let _ = unsafe { DestroyIcon(self.0) };
    }
}

struct Bitmap(HBITMAP);

impl Drop for Bitmap {
    fn drop(&mut self) {
        // SAFETY: made for us, and ended only here; null is refused.
        let _ = unsafe { DeleteObject(self.0.into()) };
    }
}

impl Bitmap {
    /// Width and height.
    fn size(&self) -> Option<(i32, i32)> {
        let mut about = BITMAP::default();
        let bytes = i32::try_from(size::<BITMAP>()).ok()?;
        // SAFETY: a live bitmap, and a place of the size given.
        let known = unsafe { GetObjectW(self.0.into(), bytes, Some((&raw mut about).cast())) };
        let fits = |side| (1..=LARGEST).contains(&side);
        (known != 0 && fits(about.bmWidth) && fits(about.bmHeight))
            .then_some((about.bmWidth, about.bmHeight))
    }

    /// The pixels, 4 bytes each, rows from top to bottom.
    fn pixels(&self, width: i32, height: i32) -> Option<Vec<u8>> {
        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size::<BITMAPINFOHEADER>(),
                biWidth: width,
                // Less than zero: from the top.
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..BITMAPINFOHEADER::default()
            },
            ..BITMAPINFO::default()
        };
        let mut pixels = vec![0; usize::try_from(width.checked_mul(height)?).ok()? * 4];
        let rows = u32::try_from(height).ok()?;
        // SAFETY: the screen's; given back below.
        let screen = unsafe { GetDC(None) };
        // SAFETY: live handles, and room for the pixels `info` describes.
        let read = unsafe {
            GetDIBits(
                screen,
                self.0,
                0,
                rows,
                Some(pixels.as_mut_ptr().cast()),
                &raw mut info,
                DIB_RGB_COLORS,
            )
        };
        // SAFETY: from `GetDC` above.
        unsafe { ReleaseDC(None, screen) };
        (read == height).then_some(pixels)
    }
}

/// The first icon of a file, at the size Windows uses for large icons.
pub(super) fn of_file(path: &str) -> Option<Icon> {
    let mut icon = HICON::default();
    // SAFETY: a null-terminated path, and a place for the one icon asked for.
    let found = unsafe { ExtractIconExW(&HSTRING::from(path), 0, Some(&raw mut icon), None, 1) };
    if found == 0 || icon.is_invalid() {
        return None;
    }
    let icon = Handle(icon);
    let mut about = ICONINFO::default();
    // SAFETY: a live icon; the two bitmaps are ours from here on.
    unsafe { GetIconInfo(icon.0, &raw mut about) }.ok()?;
    let (colours, mask) = (Bitmap(about.hbmColor), Bitmap(about.hbmMask));
    // An icon in black and white has no colours: none is shown.
    let (width, height) = colours.size()?;
    let mask = mask.pixels(width, height);
    Some(Icon {
        width: u32::try_from(width).ok()?,
        height: u32::try_from(height).ok()?,
        rgba: icon_pixels(colours.pixels(width, height)?, mask.as_deref()),
    })
}
