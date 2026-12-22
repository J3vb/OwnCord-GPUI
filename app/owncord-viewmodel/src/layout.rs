//! `Layout`: how the user left the window (D-233), by server key: the folded
//! sidebar groups. Saved at each change and read back at the next start.
//!
//! What a folded group still shows is ported from J3vb/OwnCord
//! `Client/src/features/channels/channelRowModel.ts`
//! (`rowVisibleWhenCollapsed`; AGPL-3.0).

use std::sync::Arc;

use owncord_client::layout::{LayoutFile, LayoutSink};
use owncord_client::types::ChannelKind;

use crate::channel_tree::GroupKey;

/// The saved layout of every server.
#[derive(Default)]
pub struct Layout {
    file: LayoutFile,
    sink: Option<Arc<dyn LayoutSink>>,
}

impl std::fmt::Debug for Layout {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Layout")
            .field("servers", &self.file.servers.len())
            .field("saved", &self.sink.is_some())
            .finish()
    }
}

impl Layout {
    /// The layout in `file`, saved through `sink`.
    #[must_use]
    pub fn new(file: LayoutFile, sink: Option<Arc<dyn LayoutSink>>) -> Self {
        Self { file, sink }
    }

    /// Whether the group `key` of `server` is folded.
    #[must_use]
    pub fn folded(&self, server: &str, key: &GroupKey) -> bool {
        let Some(saved) = self.file.servers.get(server) else {
            return false;
        };
        !saved.folded.is_empty() && key.id().is_some_and(|id| saved.folded.contains(&*id))
    }

    /// Folds or unfolds groups of `server`; a group without a header does
    /// not fold. Returns whether anything changed.
    pub fn set_folded<'a>(
        &mut self,
        server: &str,
        keys: impl IntoIterator<Item = &'a GroupKey>,
        folded: bool,
    ) -> bool {
        let mut next = self.file.clone();
        let saved = next.servers.entry(server.to_owned()).or_default();
        for id in keys.into_iter().filter_map(GroupKey::id) {
            if folded {
                saved.folded.insert(id.into_owned());
            } else {
                saved.folded.remove(&*id);
            }
        }
        next.servers.retain(|_, s| *s != Default::default());
        self.replace(next)
    }

    /// Takes over `next` and saves it, unless nothing changed or it would
    /// not fit the file.
    fn replace(&mut self, next: LayoutFile) -> bool {
        if next == self.file || !next.within_bounds() {
            return false;
        }
        self.file = next;
        if let Some(sink) = &self.sink {
            sink.layout_changed(&self.file);
        }
        true
    }
}

/// What decides whether a channel shows under its folded header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FoldedRow {
    /// The channel's kind.
    pub kind: ChannelKind,
    /// The main pane shows it.
    pub open: bool,
    /// It has unread messages.
    pub unread: bool,
    /// Its unread mentions.
    pub mentions: u32,
    /// The user muted it.
    pub muted: bool,
    /// Someone is in it (a voice channel), the user included.
    pub occupied: bool,
}

impl FoldedRow {
    /// Whether it still shows: the open channel, any mention, unread
    /// messages the user did not mute, and a call with people in it.
    #[must_use]
    pub fn shows(self) -> bool {
        self.open
            || self.mentions > 0
            || if self.kind == ChannelKind::Voice {
                self.occupied
            } else {
                self.unread && !self.muted
            }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use owncord_client::types::CategoryId;

    use super::*;

    const HOME: &str = "chat.example";

    fn cat(n: i64) -> GroupKey {
        GroupKey::Category(CategoryId::new(n).unwrap())
    }

    #[test]
    fn folds_are_kept_per_server_and_only_a_change_is_saved() {
        #[derive(Default)]
        struct Saved(Mutex<Vec<LayoutFile>>);
        impl LayoutSink for Saved {
            fn layout_changed(&self, file: &LayoutFile) {
                self.0.lock().unwrap().push(file.clone());
            }
        }
        let saved = Arc::new(Saved::default());
        let mut l = Layout::new(LayoutFile::default(), Some(Arc::clone(&saved) as _));
        let named = GroupKey::Named("cat:1".into());
        assert!(l.set_folded(HOME, [&cat(1), &GroupKey::VoiceFallback], true));
        assert!(l.folded(HOME, &cat(1)) && l.folded(HOME, &GroupKey::VoiceFallback));
        assert!(!l.folded(HOME, &named), "a name is not an id");
        assert!(!l.folded("other.example", &cat(1)));
        assert!(!l.set_folded(HOME, [&cat(1)], true));
        assert!(!l.set_folded(HOME, [&GroupKey::Uncategorized], true));

        // The next start.
        let last = saved.0.lock().unwrap().last().cloned().unwrap();
        let mut again = Layout::new(last, None);
        assert!(again.folded(HOME, &cat(1)));
        assert!(again.set_folded(HOME, [&cat(1), &GroupKey::VoiceFallback], false));
        assert!(again.file.servers.is_empty(), "nothing is left behind");
        assert_eq!(saved.0.lock().unwrap().len(), 1);
    }

    #[test]
    fn a_folded_group_keeps_what_needs_the_user() {
        let quiet = FoldedRow {
            kind: ChannelKind::Text,
            open: false,
            unread: false,
            mentions: 0,
            muted: false,
            occupied: false,
        };
        assert!(!quiet.shows());
        assert!(
            FoldedRow {
                open: true,
                ..quiet
            }
            .shows()
        );
        let unread = FoldedRow {
            unread: true,
            ..quiet
        };
        assert!(unread.shows());
        let muted = FoldedRow {
            muted: true,
            ..unread
        };
        assert!(!muted.shows());
        assert!(
            FoldedRow {
                mentions: 1,
                ..muted
            }
            .shows()
        );
        let voice = FoldedRow {
            kind: ChannelKind::Voice,
            ..unread
        };
        assert!(!voice.shows(), "a voice row draws no plain unread");
        assert!(
            FoldedRow {
                occupied: true,
                ..voice
            }
            .shows()
        );
    }
}
