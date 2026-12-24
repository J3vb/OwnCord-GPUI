//! The taskbar overlay icon (`ITaskbarList3::SetOverlayIcon`).

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
    CoUninitialize,
};
use windows::Win32::UI::Shell::{ITaskbarList3, TaskbarList};
use windows::Win32::UI::WindowsAndMessaging::{CreateIcon, DestroyIcon, HICON};
use windows::core::HSTRING;

use super::{NativeWindow, TaskbarError};
use crate::tray::TrayIcon;

/// Shows `icon` over the window's taskbar button, or clears it (`None`).
/// `description` is the text Windows gives assistive tools. Call on the UI
/// thread that owns the window.
///
/// # Errors
///
/// When the image is malformed or Windows refuses the change.
pub fn set_overlay(
    window: NativeWindow,
    icon: Option<&TrayIcon>,
    description: &str,
) -> Result<(), TaskbarError> {
    let NativeWindow::Win32(hwnd) = window;
    let hwnd = HWND(hwnd as *mut core::ffi::c_void);
    let _com = Com::enter();
    let refused = |e: windows::core::Error| TaskbarError::Refused(e.to_string());
    // SAFETY: COM is initialised on this thread (`_com`, or by GPUI's
    // OleInitialize); TaskbarList is an in-process class.
    let taskbar: ITaskbarList3 =
        unsafe { CoCreateInstance(&TaskbarList, None, CLSCTX_INPROC_SERVER) }.map_err(refused)?;
    // SAFETY: a live interface pointer from CoCreateInstance.
    unsafe { taskbar.HrInit() }.map_err(refused)?;
    let hicon = icon.map(hicon).transpose()?;
    // SAFETY: `hwnd` is a window of this process; the taskbar copies the
    // icon, which is destroyed below.
    let set = unsafe {
        taskbar.SetOverlayIcon(
            hwnd,
            hicon.as_ref().map_or(HICON::default(), |h| h.0),
            &HSTRING::from(description),
        )
    };
    set.map_err(refused)
}

/// COM for this call, released on drop when this call started it.
struct Com(bool);

impl Com {
    fn enter() -> Self {
        // SAFETY: no reserved pointer; an apartment already set up on this
        // thread returns an error that leaves it as it was.
        Self(unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok())
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: balances the successful CoInitializeEx above.
            unsafe { CoUninitialize() };
        }
    }
}

/// An icon handle destroyed on drop.
struct OwnedIcon(HICON);

impl Drop for OwnedIcon {
    fn drop(&mut self) {
        // SAFETY: a handle from CreateIcon that nothing else owns.
        let _ = unsafe { DestroyIcon(self.0) };
    }
}

/// A 32-bit icon from RGBA8; the alpha channel carries the shape, so the
/// AND mask is all zero.
fn hicon(icon: &TrayIcon) -> Result<OwnedIcon, TaskbarError> {
    let (w, h) = (
        i32::try_from(icon.width).map_err(|_| TaskbarError::BadIcon)?,
        i32::try_from(icon.height).map_err(|_| TaskbarError::BadIcon)?,
    );
    let pixels = usize::try_from(u64::from(icon.width) * u64::from(icon.height))
        .map_err(|_| TaskbarError::BadIcon)?;
    if pixels.checked_mul(4) != Some(icon.rgba.len()) || pixels == 0 {
        return Err(TaskbarError::BadIcon);
    }
    let bgra: Vec<u8> = icon
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|&[r, g, b, a]| [b, g, r, a])
        .collect();
    // Monochrome rows are padded to 16 bits.
    let mask_row = (icon.width as usize).div_ceil(16) * 2;
    let mask = vec![0u8; mask_row * icon.height as usize];
    // SAFETY: both buffers hold the sizes CreateIcon reads for `w` x `h`
    // at 1 plane and 32 bits per pixel, and outlive the call.
    let handle = unsafe { CreateIcon(None, w, h, 1, 32, mask.as_ptr(), bgra.as_ptr()) }
        .map_err(|e| TaskbarError::Refused(e.to_string()))?;
    Ok(OwnedIcon(handle))
}
