//! The windows of their own that videos and the whole call play in.

use owncord_client::types::VideoSource;

use super::CallGrid;

impl CallGrid {
    /// Whether `source` plays in a window of its own.
    pub fn popped(&self, source: VideoSource) -> bool {
        self.popped.contains(&source)
    }

    /// The videos in windows of their own.
    pub fn pop_outs(&self) -> impl Iterator<Item = VideoSource> {
        self.popped.iter().copied()
    }

    /// Moves `source` to a window of its own, or back into the call. One
    /// that waited for a click plays there. Whether that changed anything.
    pub fn pop_out(&mut self, source: VideoSource, out: bool) -> bool {
        if !self.videos.contains(&source) || self.popped(source) == out {
            return false;
        }
        if out {
            self.play(source, true);
            self.focus.take_if(|f| f.on == source);
            self.popped.insert(source)
        } else {
            self.popped.remove(&source)
        }
    }

    /// Whether the whole call is in a window of its own.
    pub fn out(&self) -> bool {
        self.out
    }

    /// Whether the main pane shows the channel's chat instead of the call.
    pub fn closed(&self) -> bool {
        self.closed
    }

    /// Shows the chat instead of the call, or the call again. Whether that
    /// changed anything. The stage ends with the call view.
    pub(crate) fn set_closed(&mut self, closed: bool) -> bool {
        let closed = closed && self.place.is_some();
        if closed {
            self.focus = None;
        }
        std::mem::replace(&mut self.closed, closed) != closed
    }

    /// Whether a tile lies over the whole main window, and hides the rest of
    /// it.
    pub fn covers(&self) -> bool {
        self.covers
    }

    /// A tile lies over the whole main window, or no more. Whether that
    /// changed anything.
    pub fn set_covers(&mut self, covers: bool) -> bool {
        std::mem::replace(&mut self.covers, covers) != covers
    }

    /// Whether the panel of a DM's call is one row.
    pub fn folded(&self) -> bool {
        self.folded
    }

    /// Folds the panel of a DM's call to one row, or opens it, for every DM
    /// until the app ends. Whether that changed anything.
    pub fn set_folded(&mut self, folded: bool) -> bool {
        std::mem::replace(&mut self.folded, folded) != folded
    }

    /// How often a window was asked to the front, and which the last time:
    /// the one of this video, or that of the whole call.
    pub fn raised(&self) -> (u64, Option<VideoSource>) {
        self.raised
    }

    /// Asks the window of a video, or that of the whole call, to the front.
    pub fn raise(&mut self, which: Option<VideoSource>) {
        self.raised = (self.raised.0 + 1, which);
    }

    /// Moves the whole call to a window of its own, or back. Whether that
    /// changed anything.
    pub(crate) fn set_out(&mut self, out: bool) -> bool {
        let out = out && self.place.is_some();
        std::mem::replace(&mut self.out, out) != out
    }
}
