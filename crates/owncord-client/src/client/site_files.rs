//! The files from other sites kept in memory for the pictures.

use super::*;

impl ClientHandle {
    /// Lets go of files from other sites (GIFs, preview pictures) until at
    /// most `max_bytes` of them are kept, the one used longest ago first.
    /// Files nobody asks for go by themselves after a few minutes; call this
    /// when the app gives memory back at once, for example with its window
    /// closed. One that is needed again is fetched again.
    pub fn trim_site_files(&self, max_bytes: usize) {
        self.inner.broker.trim(max_bytes);
    }
}
