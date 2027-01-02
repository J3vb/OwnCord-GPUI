//! The saved window layout (D-233): the document and where its changes go.
//! The view models own the live value; nothing here decides on it.

use std::collections::{BTreeMap, BTreeSet};

pub use owncord_persist::{
    Document, LayoutFile, MAX_FOLDER_NAME_CHARS, MAX_LAYOUT_STICKERS, MAX_WINDOW_SIDE, TabFolder,
    TabPlace, WindowPlace,
};

/// How the current client was arranged, which an import takes over. Servers
/// are named by our key.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FoundLayout {
    /// The order of the server tabs and their folders.
    pub tabs: Vec<TabPlace>,
    /// The sidebar leaves out the channels the user muted.
    pub hide_muted: bool,
    /// The folded groups per server, by the ids the sidebar gives them here.
    pub folded: BTreeMap<String, BTreeSet<String>>,
}

/// Receives every change as the whole document, to queue a disk write. It
/// must not block.
pub trait LayoutSink: Send + Sync + 'static {
    /// The layout changed.
    fn layout_changed(&self, file: &LayoutFile);
}
