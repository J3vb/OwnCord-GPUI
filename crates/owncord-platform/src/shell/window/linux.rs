//! X11 (also under Xwayland): the window manager's `_NET_WM_STATE` requests
//! (the Extended Window Manager Hints).

use x11rb::connection::Connection as _;
use x11rb::protocol::xproto::{AtomEnum, ClientMessageEvent, ConnectionExt as _, EventMask};

use super::WindowError;
use crate::taskbar::NativeWindow;

const REMOVE: u32 = 0;
const ADD: u32 = 1;
/// The request comes from an application, not from a pager.
const APPLICATION: u32 = 1;

fn refused(e: impl std::fmt::Display) -> WindowError {
    WindowError(e.to_string())
}

pub(super) fn can_keep_above(window: NativeWindow) -> bool {
    let NativeWindow::X11(_) = window;
    supported().unwrap_or(false)
}

/// Whether the window manager says it knows the "above" state.
fn supported() -> Result<bool, WindowError> {
    let (x, screen) = x11rb::connect(None).map_err(refused)?;
    let root = x.setup().roots.get(screen).ok_or_else(no_screen)?.root;
    let supported = x
        .intern_atom(true, b"_NET_SUPPORTED")
        .map_err(refused)?
        .reply()
        .map_err(refused)?
        .atom;
    let above = x
        .intern_atom(true, b"_NET_WM_STATE_ABOVE")
        .map_err(refused)?
        .reply()
        .map_err(refused)?
        .atom;
    if supported == x11rb::NONE || above == x11rb::NONE {
        return Ok(false);
    }
    let list = x
        .get_property(false, root, supported, AtomEnum::ATOM, 0, 4096)
        .map_err(refused)?
        .reply()
        .map_err(refused)?;
    Ok(list
        .value32()
        .is_some_and(|mut atoms| atoms.any(|a| a == above)))
}

pub(super) fn keep_above(window: NativeWindow, on: bool) -> Result<(), WindowError> {
    let NativeWindow::X11(window) = window;
    let (x, screen) = x11rb::connect(None).map_err(refused)?;
    let root = x.setup().roots.get(screen).ok_or_else(no_screen)?.root;
    let atom = |name: &'static [u8]| -> Result<u32, WindowError> {
        Ok(x.intern_atom(false, name)
            .map_err(refused)?
            .reply()
            .map_err(refused)?
            .atom)
    };
    let (state, above) = (atom(b"_NET_WM_STATE")?, atom(b"_NET_WM_STATE_ABOVE")?);
    let action = if on { ADD } else { REMOVE };
    let message = ClientMessageEvent::new(32, window, state, [action, above, 0, APPLICATION, 0]);
    x.send_event(
        false,
        root,
        EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
        message,
    )
    .map_err(refused)?
    .check()
    .map_err(refused)
}

fn no_screen() -> WindowError {
    WindowError("the display has no such screen".into())
}
