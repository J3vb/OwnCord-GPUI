//! `Layout`: how the user left the window (D-233): where it stood, whether
//! the member list was hidden and, by server key, the folded groups of the
//! sidebar and the member list and the open DM tabs; the recent emoji, the
//! skin tone and the widths of the thread panel and the member list too
//! (D-385). Saved at each change and read back at the next start.
//!
//! What a folded group still shows is ported from J3vb/OwnCord
//! `Client/src/features/channels/channelRowModel.ts`
//! (`rowVisibleWhenCollapsed`; AGPL-3.0).

use std::borrow::Cow;
use std::collections::BTreeSet;
use std::sync::Arc;

use owncord_client::layout::{
    FoundLayout, LayoutFile, LayoutSink, MAX_LAYOUT_STICKERS, TabPlace, WindowPlace,
};
use owncord_client::types::{ChannelId, ChannelKind, UserId};

use crate::channels::tree::GroupKey;
use crate::conversation::emoji_catalog::{RecentEmoji, SkinTone};
use crate::people::groups::GroupKind;
use crate::servers::tab_order::{TabEdit, edited, joined};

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
        self.folds(server)
            .is_some_and(|folds| key.id().is_some_and(|id| folds.contains(&*id)))
    }

    /// Whether the group `kind` of `server`'s member list is folded.
    #[must_use]
    pub fn members_folded(&self, server: &str, kind: &GroupKind) -> bool {
        self.folds(server)
            .is_some_and(|folds| folds.contains(&kind.id()))
    }

    /// The ids of the folded groups of `server`, `None` without any.
    fn folds(&self, server: &str) -> Option<&BTreeSet<String>> {
        let saved = self.file.servers.get(server)?;
        Some(&saved.folded).filter(|folds| !folds.is_empty())
    }

    /// Folds or unfolds groups of `server`; a group without a header does
    /// not fold. Returns whether anything changed.
    pub fn set_folded<'a>(
        &mut self,
        server: &str,
        keys: impl IntoIterator<Item = &'a GroupKey>,
        folded: bool,
    ) -> bool {
        let ids = keys.into_iter().filter_map(GroupKey::id);
        self.fold(server, ids.map(Cow::into_owned), folded)
    }

    /// Folds or unfolds a group of `server`'s member list. Returns whether
    /// anything changed.
    pub fn set_members_folded(&mut self, server: &str, kind: &GroupKind, folded: bool) -> bool {
        self.fold(server, [kind.id()], folded)
    }

    fn fold(&mut self, server: &str, ids: impl IntoIterator<Item = String>, folded: bool) -> bool {
        let mut next = self.file.clone();
        let saved = next.servers.entry(server.to_owned()).or_default();
        for id in ids {
            if folded {
                saved.folded.insert(id);
            } else {
                saved.folded.remove(&id);
            }
        }
        next.servers.retain(|_, s| *s != Default::default());
        self.replace(next)
    }

    /// Whether the user closed the welcome message `text` of `server`.
    #[must_use]
    pub fn welcome_closed(&self, server: &str, text: &str) -> bool {
        let closed = self.file.servers.get(server);
        closed.and_then(|s| s.welcome_closed.as_deref()) == Some(text)
    }

    /// The user closed the welcome message `text` of `server`. Returns
    /// whether anything changed.
    pub fn close_welcome(&mut self, server: &str, text: &str) -> bool {
        let mut next = self.file.clone();
        let saved = next.servers.entry(server.to_owned()).or_default();
        saved.welcome_closed = Some(text.to_owned());
        self.replace(next)
    }

    /// Where the window stood, once it was placed.
    #[must_use]
    pub fn window(&self) -> Option<WindowPlace> {
        self.file.window
    }

    /// The window stands at `place` now. Returns whether anything changed.
    pub fn set_window(&mut self, place: WindowPlace) -> bool {
        if self.file.window == Some(place) {
            return false;
        }
        let mut next = self.file.clone();
        next.window = Some(place);
        self.replace(next)
    }

    /// Whether the user hid the member list.
    #[must_use]
    pub fn members_hidden(&self) -> bool {
        self.file.members_hidden
    }

    /// The user hid the member list, or shows it. Returns whether anything
    /// changed.
    pub fn set_members_hidden(&mut self, hidden: bool) -> bool {
        if self.file.members_hidden == hidden {
            return false;
        }
        let mut next = self.file.clone();
        next.members_hidden = hidden;
        self.replace(next)
    }

    /// Whether the sidebar leaves out the channels the user muted.
    #[must_use]
    pub fn hide_muted(&self) -> bool {
        self.file.hide_muted
    }

    /// The user leaves muted channels out of the sidebar, or shows them.
    /// Returns whether anything changed.
    pub fn set_hide_muted(&mut self, hide: bool) -> bool {
        let mut next = self.file.clone();
        next.hide_muted = hide;
        self.replace(next)
    }

    /// Whether the user was told that the app goes on in the tray.
    #[must_use]
    pub fn tray_told(&self) -> bool {
        self.file.tray_told
    }

    /// The user was told that the app goes on in the tray.
    pub fn set_tray_told(&mut self) {
        if !self.file.tray_told {
            let mut next = self.file.clone();
            next.tray_told = true;
            self.replace(next);
        }
    }

    /// The emoji picked last and the skin tone, as they were kept.
    #[must_use]
    pub fn recent_emoji(&self) -> RecentEmoji {
        let tone = SkinTone::ALL.get(usize::from(self.file.skin_tone));
        RecentEmoji::kept(&self.file.recent_emoji, tone.copied().unwrap_or_default())
    }

    /// Keeps `recent` and its skin tone. Returns whether anything changed.
    pub fn set_recent_emoji(&mut self, recent: &RecentEmoji) -> bool {
        let tone = (SkinTone::ALL.iter()).position(|t| *t == recent.tone());
        let mut next = self.file.clone();
        next.skin_tone = tone.and_then(|t| u8::try_from(t).ok()).unwrap_or(0);
        next.recent_emoji = recent.list().iter().map(ToString::to_string).collect();
        self.replace(next)
    }

    /// The thread panel's width, once the user chose one.
    #[must_use]
    pub fn thread_width(&self) -> Option<u32> {
        self.file.thread_width
    }

    /// The user chose the thread panel's width; `None` is the default
    /// again. Returns whether anything changed.
    pub fn set_thread_width(&mut self, width: Option<u32>) -> bool {
        if self.file.thread_width == width {
            return false;
        }
        let mut next = self.file.clone();
        next.thread_width = width;
        self.replace(next)
    }

    /// The member list's width, once the user chose one.
    #[must_use]
    pub fn member_width(&self) -> Option<u32> {
        self.file.member_width
    }

    /// The user chose the member list's width; `None` is the default again.
    /// Returns whether anything changed.
    pub fn set_member_width(&mut self, width: Option<u32>) -> bool {
        let mut next = self.file.clone();
        next.member_width = width;
        self.replace(next)
    }

    /// The server shown last, by key.
    #[must_use]
    pub fn shown_server(&self) -> Option<&str> {
        self.file.shown_server.as_deref()
    }

    /// The server `server` is shown now. Returns whether anything changed.
    pub fn set_shown_server(&mut self, server: &str) -> bool {
        if self.file.shown_server.as_deref() == Some(server) {
            return false;
        }
        let mut next = self.file.clone();
        next.shown_server = Some(server.to_owned());
        self.replace(next)
    }

    /// The order of the server tabs and their folders.
    #[must_use]
    pub fn tabs(&self) -> &[TabPlace] {
        &self.file.tabs
    }

    /// Changes the row of server tabs of the servers `known` (open or
    /// saved); the others leave it. Returns whether anything changed.
    pub fn edit_tabs(&mut self, known: &[&str], edit: &TabEdit) -> bool {
        let mut next = self.file.clone();
        next.tabs = edited(&self.file.tabs, known, edit);
        self.replace(next)
    }

    /// Takes over how the current client was arranged, for the servers
    /// `added` by an import; those that were `here` before stay as they are.
    /// Returns whether anything changed.
    pub fn take_over(&mut self, found: &FoundLayout, here: &[&str], added: &[&str]) -> bool {
        if added.is_empty() {
            return false;
        }
        let mut next = self.file.clone();
        if !found.tabs.is_empty() {
            next.tabs = joined(&self.file.tabs, here, &found.tabs, added);
        }
        next.hide_muted |= found.hide_muted;
        for (server, folded) in &found.folded {
            if added.contains(&&**server) {
                let saved = next.servers.entry(server.clone()).or_default();
                saved.folded.extend(folded.iter().cloned());
            }
        }
        self.replace(next)
    }

    /// The DM tabs `user` had on `server`, newest first; none while the
    /// saved ones are another account's.
    #[must_use]
    pub fn dm_tabs(&self, server: &str, user: UserId) -> Vec<ChannelId> {
        let saved = self.file.servers.get(server);
        let saved = saved.filter(|s| s.dm_user == Some(user.get()));
        let ids = saved.map_or(&[][..], |s| &s.dm_tabs);
        ids.iter().filter_map(|id| ChannelId::new(*id)).collect()
    }

    /// Keeps `tabs` as `user`'s on `server`. Returns whether anything
    /// changed.
    pub fn set_dm_tabs(&mut self, server: &str, user: UserId, tabs: &[ChannelId]) -> bool {
        let owner = (!tabs.is_empty()).then(|| user.get());
        let saved = self.file.servers.get(server);
        let same = saved.map_or(tabs.is_empty(), |s| {
            s.dm_user == owner && s.dm_tabs.iter().copied().eq(tabs.iter().map(|c| c.get()))
        });
        if same {
            return false;
        }
        let mut next = self.file.clone();
        let saved = next.servers.entry(server.to_owned()).or_default();
        saved.dm_tabs = tabs.iter().map(|c| c.get()).collect();
        saved.dm_user = owner;
        next.servers.retain(|_, s| *s != Default::default());
        self.replace(next)
    }

    /// The width and height the user gave the DM popup on `server`; `None`
    /// while it has the default.
    #[must_use]
    pub fn dm_popup(&self, server: &str) -> Option<(u32, u32)> {
        self.file.servers.get(server).and_then(|s| s.dm_popup)
    }

    /// The user gave the DM popup on `server` a size; `None` is the default
    /// again. Returns whether anything changed.
    pub fn set_dm_popup(&mut self, server: &str, size: Option<(u32, u32)>) -> bool {
        let mut next = self.file.clone();
        next.servers.entry(server.to_owned()).or_default().dm_popup = size;
        next.servers.retain(|_, s| *s != Default::default());
        self.replace(next)
    }

    /// The stickers `user` sent last on `server`, newest first.
    #[must_use]
    pub fn recent_stickers(&self, server: &str, user: UserId) -> &[i64] {
        let saved = self.file.servers.get(server);
        let saved = saved.filter(|s| s.sticker_user == Some(user.get()));
        saved.map_or(&[], |s| &s.stickers)
    }

    /// `user` sent the sticker `id` on `server`. Returns whether anything
    /// changed.
    pub fn sticker_sent(&mut self, server: &str, user: UserId, id: i64) -> bool {
        let mut ids = vec![id];
        let before = self.recent_stickers(server, user).iter();
        ids.extend(before.copied().filter(|other| *other != id));
        ids.truncate(MAX_LAYOUT_STICKERS);
        let mut next = self.file.clone();
        let saved = next.servers.entry(server.to_owned()).or_default();
        saved.stickers = ids;
        saved.sticker_user = Some(user.get());
        self.replace(next)
    }

    /// Drops how `server` was left: the user removed it. Returns whether
    /// anything changed.
    pub fn forget_server(&mut self, server: &str) -> bool {
        let mut next = self.file.clone();
        next.servers.remove(server);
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

    /// A role keeps its fold through a rename, and a group of the sidebar
    /// with the same number is another one. The width is every server's.
    #[test]
    fn the_member_list_is_kept_as_it_was_left() {
        use owncord_client::types::RoleId;
        let role = GroupKind::Role(RoleId::new(1).unwrap());
        let named = GroupKind::Unlisted("online".into());
        let mut l = Layout::default();
        assert!(l.set_members_folded(HOME, &role, true));
        assert!(!l.set_members_folded(HOME, &role, true));
        assert!(l.set_members_folded(HOME, &GroupKind::Offline, true));
        assert!(l.set_member_width(Some(300)));
        let mut again = Layout::new(l.file.clone(), None);
        assert!(again.members_folded(HOME, &role));
        assert!(again.members_folded(HOME, &GroupKind::Offline));
        assert!(!again.members_folded(HOME, &GroupKind::Online));
        assert!(!again.folded(HOME, &cat(1)) && !again.members_folded("other.example", &role));
        assert_eq!(again.member_width(), Some(300));

        for kind in [&role, &GroupKind::Offline] {
            assert!(again.set_members_folded(HOME, kind, false));
        }
        assert!(again.file.servers.is_empty(), "nothing is left behind");
        assert!(again.set_members_folded(HOME, &named, true));
        assert!(
            !again.members_folded(HOME, &GroupKind::Online),
            "a role of that name"
        );
    }

    #[test]
    fn an_import_arranges_only_the_servers_it_added() {
        let voice = std::collections::BTreeSet::from(["voice".to_owned()]);
        let found = FoundLayout {
            tabs: ["b", "a", HOME].map(|k| TabPlace::Server(k.into())).into(),
            hide_muted: true,
            folded: [("a".to_owned(), voice.clone()), (HOME.to_owned(), voice)].into(),
        };
        let mut l = Layout::default();
        assert!(!l.take_over(&found, &[HOME], &[]));
        assert!(!l.hide_muted(), "nothing new, nothing changes");
        assert!(l.take_over(&found, &[HOME], &["a", "b"]));
        let row: Vec<_> = l.tabs().iter().flat_map(TabPlace::servers).collect();
        assert_eq!(row, [HOME, "b", "a"]);
        assert!(l.hide_muted());
        assert!(l.folded("a", &GroupKey::VoiceFallback));
        assert!(!l.folded(HOME, &GroupKey::VoiceFallback));

        // Without an order of its own there, the tabs stay as they stand.
        let mut l = Layout::default();
        assert!(!l.take_over(&FoundLayout::default(), &[], &["a"]));
        assert!(l.tabs().is_empty());
    }

    /// Each server has its own; the default leaves nothing behind, and a
    /// size no window has is not kept.
    #[test]
    fn the_size_of_the_dm_popup_is_kept_per_server() {
        let mut l = Layout::default();
        assert!(!l.set_dm_popup(HOME, None));
        assert!(l.set_dm_popup(HOME, Some((500, 600))));
        assert!(!l.set_dm_popup(HOME, Some((500, 600))));
        assert!(!l.set_dm_popup(HOME, Some((0, 600))));
        let mut again = Layout::new(l.file.clone(), None);
        assert_eq!(again.dm_popup(HOME), Some((500, 600)));
        assert_eq!(again.dm_popup("other.example"), None);
        assert!(again.set_dm_popup(HOME, None));
        assert!(again.file.servers.is_empty());
    }

    /// Another account on the same server starts over.
    #[test]
    fn the_last_eight_stickers_of_an_account_are_kept() {
        let (me, other) = (UserId::new(1).unwrap(), UserId::new(2).unwrap());
        let mut l = Layout::new(LayoutFile::default(), None);
        for id in 1..=9 {
            assert!(l.sticker_sent(HOME, me, id));
        }
        assert!(l.sticker_sent(HOME, me, 5));
        assert!(!l.sticker_sent(HOME, me, 5));
        assert_eq!(l.recent_stickers(HOME, me), [5, 9, 8, 7, 6, 4, 3, 2]);
        assert!(l.recent_stickers(HOME, other).is_empty());
        assert!(l.sticker_sent(HOME, other, 1));
        assert_eq!(l.recent_stickers(HOME, other), [1]);
    }

    /// Edge case: a skin tone this build does not know is none.
    #[test]
    fn the_emoji_picks_are_kept_as_they_were() {
        let mut recent = RecentEmoji::new();
        recent.used(":wave:");
        recent.used("\u{1F440}");
        recent.set_tone(SkinTone::Dark);
        let mut l = Layout::default();
        assert!(l.set_recent_emoji(&recent));
        assert!(!l.set_recent_emoji(&recent), "nothing new to save");
        let mut again = Layout::new(l.file.clone(), None);
        let read = again.recent_emoji();
        assert_eq!(read.list(), recent.list());
        assert_eq!(read.tone(), SkinTone::Dark);
        again.file.skin_tone = 9;
        assert_eq!(again.recent_emoji().tone(), SkinTone::Default);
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
