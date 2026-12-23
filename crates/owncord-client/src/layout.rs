//! The saved window layout (D-233): the document and where its changes go.
//! The view models own the live value; nothing here decides on it.

pub use owncord_persist::{
    LayoutFile, MAX_FOLDER_NAME_CHARS, MAX_LAYOUT_STICKERS, MAX_WINDOW_SIDE, TabFolder, TabPlace,
    WindowPlace,
};

/// Receives every change as the whole document, to queue a disk write. It
/// must not block.
pub trait LayoutSink: Send + Sync + 'static {
    /// The layout changed.
    fn layout_changed(&self, file: &LayoutFile);
}
