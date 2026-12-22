//! Win32 window requests.

use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    HTCAPTION, HWND_NOTOPMOST, HWND_TOPMOST, PostMessageW, SC_MOVE, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOSIZE, SetWindowPos, WM_SYSCOMMAND,
};

use super::WindowError;
use crate::taskbar::NativeWindow;

fn done(ok: i32) -> Result<(), WindowError> {
    if ok == 0 {
        Err(WindowError(std::io::Error::last_os_error().to_string()))
    } else {
        Ok(())
    }
}

pub(super) fn keep_above(window: NativeWindow, on: bool) -> Result<(), WindowError> {
    let NativeWindow::Win32(hwnd) = window;
    let after = if on { HWND_TOPMOST } else { HWND_NOTOPMOST };
    let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
    // SAFETY: a call without pointers; Windows checks the handle itself.
    done(unsafe { SetWindowPos(hwnd as HWND, after, 0, 0, 0, 0, flags) })
}

pub(super) fn start_move(window: NativeWindow) -> Result<(), WindowError> {
    let NativeWindow::Win32(hwnd) = window;
    // GPUI holds the mouse capture during a press, and the move loop needs it.
    // SAFETY: takes no arguments; without a capture it only reports failure.
    unsafe { ReleaseCapture() };
    // What a press on a title bar asks. Posted: the move loop runs until the
    // button is released, and must not run inside GPUI's event handler.
    let command = (SC_MOVE | HTCAPTION) as usize;
    // SAFETY: a call without pointers; Windows checks the handle itself.
    done(unsafe { PostMessageW(hwnd as HWND, WM_SYSCOMMAND, command, 0) })
}
