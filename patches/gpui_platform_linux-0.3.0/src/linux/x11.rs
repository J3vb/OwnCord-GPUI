// Modified for OwnCord-GPUI (see patches/README.md): the module that hands large
// clipboard contents over in pieces (`clipboard_pieces`).

mod client;
mod clipboard;
mod clipboard_pieces;
mod display;
mod event;
mod window;
mod xim_handler;

pub(crate) use client::*;
pub(crate) use clipboard::wait_for_clipboard_handovers;
pub(crate) use display::*;
pub(crate) use event::*;
pub(crate) use window::*;
pub(crate) use xim_handler::*;
