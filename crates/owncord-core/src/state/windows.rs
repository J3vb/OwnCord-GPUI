//! Which windows are held: opening, closing, going stale, the cache of hidden
//! ones, and their snapshots.

use super::sends::echo_rows;
use super::*;
use crate::delta::{DeltaKind, HistoryEdge, Rev, WindowKey};
use crate::rows::{MessageKey, MessageRow};
use owncord_proto::MessageId;
use std::sync::Arc;

impl DomainState {
    /// The server's clock minus this device's, for times read from now on.
    pub fn set_clock_offset(&mut self, ms: i64) {
        self.clock_offset_ms = ms;
        self.members.set_clock_offset(ms);
    }

    /// The window, if open.
    pub fn window(&self, w: WindowKey) -> Option<&Window> {
        self.windows.get(&w)
    }

    /// Every open window key.
    pub fn window_keys(&self) -> Vec<WindowKey> {
        self.windows.keys().copied().collect()
    }

    /// Forgets who is in the call of the group `channel`, which the viewer
    /// just left or came back to: nobody told this session who left the call
    /// in between. The call the viewer is in stays. Returns whether anybody
    /// was forgotten.
    pub fn forget_call(&mut self, channel: ChannelId) -> bool {
        let me = self.me.as_ref().map(|m| m.id);
        if me.is_some_and(|me| self.voice_channel_of(me) == Some(channel)) {
            return false;
        }
        let before = self.voice.len();
        self.voice.edit().retain(|_, v| v.channel_id != channel);
        let forgot = self.voice.len() != before;
        if forgot {
            self.retain_voice_keys();
        }
        forgot
    }

    // ----- windows --------------------------------------------------------

    /// Opens `w` if needed and marks it visible now. `dm`: in the popup; an
    /// open DM is one in the main pane too.
    pub fn open_window(&mut self, w: WindowKey, dm: bool) {
        self.visible_clock = self.visible_clock.saturating_add(1);
        let clock = self.visible_clock;
        let win = self.windows.entry(w).or_insert_with(|| Window {
            stale: true,
            needs_fetch: true,
            newer: HistoryEdge::End,
            ..Window::default()
        });
        win.dm = dm || self.dms.contains(w.0);
        win.last_visible = clock;
        if let Some((pw, id)) = self.pending_jump
            && pw == w
        {
            self.pending_jump = None;
            win.anchor = Some(id);
            win.jump_owed = true;
        }
    }

    /// Drops every window with its rows: another server is on screen. The
    /// view dropped them too, so there is nothing to tell it.
    pub fn close_windows(&mut self) {
        self.windows.clear();
    }

    /// Drops window `w` with its rows. The view holds the same rows: told,
    /// it frees them too.
    pub(super) fn unload(&mut self, w: WindowKey) -> Vec<DeltaKind> {
        let Some(win) = self.windows.remove(&w).filter(|win| !win.rows.is_empty()) else {
            return Vec::new();
        };
        let keys = win.rows.keys().map(|id| MessageKey::Server(*id)).collect();
        vec![
            DeltaKind::MessagesUnloaded { window: w, keys },
            // Opened again, it is loading, not an empty channel.
            DeltaKind::HistoryChanged {
                window: w,
                older: HistoryEdge::More,
                newer: HistoryEdge::End,
            },
        ]
    }

    /// Marks a window stale (it lost its subscription) and trims the recent
    /// cache. Returns the deltas. Old history a jump brought in goes with the
    /// visit: the next one starts at the newest messages.
    pub fn mark_stale(&mut self, w: WindowKey, visible: &[WindowKey]) -> Vec<DeltaKind> {
        let mut out = Vec::new();
        if (self.windows.get(&w)).is_some_and(|win| win.detached() && !win.jump_owed) {
            out.extend(self.unload(w));
        }
        if let Some(win) = self.windows.get_mut(&w) {
            // DMs arrive without a subscription.
            if !win.dm {
                win.interrupt();
                win.unseen_changes = true;
            }
            if !win.stale {
                win.stale = true;
                out.push(DeltaKind::WindowFreshness {
                    window: w,
                    stale: true,
                });
            }
        }
        // Keep at most CACHED_WINDOWS non-visible windows, trimmed.
        let mut hidden: Vec<(u64, WindowKey)> = self
            .windows
            .iter()
            .filter(|(k, _)| !visible.contains(k))
            .map(|(k, v)| (v.last_visible, *k))
            .collect();
        hidden.sort();
        while hidden.len() > CACHED_WINDOWS {
            let (_, k) = hidden.remove(0);
            out.extend(self.unload(k));
        }
        for (_, k) in hidden {
            // A window with an older page in flight keeps its rows until
            // the page lands.
            if let Some(win) = self.windows.get_mut(&k)
                && win.older != HistoryEdge::Loading
            {
                win.history = false;
                let mut keys = Vec::new();
                while win.rows.len() > CACHED_ROWS {
                    if let Some((id, _)) = win.rows.pop_first() {
                        keys.push(MessageKey::Server(id));
                    }
                    win.older = HistoryEdge::More;
                    win.cursor_older = None;
                }
                if !keys.is_empty() {
                    out.push(DeltaKind::MessagesUnloaded { window: k, keys });
                    out.push(win.edges(k));
                }
            }
        }
        out
    }

    /// The connection is gone: each window is complete up to what it holds.
    pub fn connection_lost(&mut self) {
        for win in self.windows.values_mut() {
            win.whole_at_drop |= win.coverage == Coverage::Whole;
            win.interrupt();
        }
        self.read.connection_lost();
    }

    /// The server replays nothing (a full resync): any window may have
    /// missed messages, edits and deletes.
    pub fn frames_lost(&mut self) {
        for win in self.windows.values_mut() {
            win.whole_at_drop = false;
            win.interrupt();
            win.unseen_changes = true;
        }
    }

    /// A resume replays every DM frame: DM windows that were whole when the
    /// connection dropped are whole again.
    pub fn dms_replayed(&mut self) {
        for win in self.windows.values_mut() {
            if win.dm && std::mem::take(&mut win.whole_at_drop) {
                win.coverage = Coverage::Whole;
            }
        }
    }

    /// Records an activity hint for an open window.
    pub fn hint_activity(&mut self, w: WindowKey, message: MessageId) {
        if let Some(win) = self.windows.get_mut(&w) {
            win.hint(message);
        }
    }

    /// Whether a hint named a message `w` should hold and does not, or
    /// deletes took all its rows and left older ones, while nothing is
    /// reading: the window needs a revalidation. Answers once per hint and
    /// delete.
    pub fn take_behind(&mut self, w: WindowKey) -> bool {
        let Some(win) = self.windows.get_mut(&w) else {
            return false;
        };
        if win.fetching {
            return false;
        }
        // A page starts at a row: without one only a revalidation reads on.
        let thinned = std::mem::take(&mut win.thinned);
        if thinned && win.rows.is_empty() && (win.older != HistoryEdge::End || win.detached()) {
            return true;
        }
        if win.detached() {
            return false;
        }
        let oldest = win.rows.keys().next().copied();
        let hinted = std::mem::take(&mut win.hinted);
        let missing = hinted.iter().copied().find(|id| {
            oldest.is_none_or(|o| *id > o)
                && !win.rows.contains_key(id)
                && !win.recent_deletes.contains(id)
        });
        let Some(id) = missing else {
            return false;
        };
        win.broken_above(win.rows.range(..id).next_back().map(|(k, _)| *k));
        true
    }

    /// The history edges of `w` (older, newer).
    pub fn history_edges(&self, w: WindowKey) -> Option<(HistoryEdge, HistoryEdge)> {
        self.windows.get(&w).map(|win| (win.older, win.newer))
    }

    /// The history edges of `w` as a delta.
    pub fn edges_delta(&self, w: WindowKey) -> Option<DeltaKind> {
        self.windows.get(&w).map(|win| win.edges(w))
    }

    /// Whether `w` is detached from the live tail (deep in history).
    pub fn is_detached(&self, w: WindowKey) -> bool {
        self.windows.get(&w).is_some_and(Window::detached)
    }

    /// Whether `w` is a DM window.
    pub fn is_dm(&self, w: WindowKey) -> bool {
        self.windows.get(&w).is_some_and(|win| win.dm)
    }

    /// Whether `w` waits for a read to vouch for its rows again.
    pub fn is_stale(&self, w: WindowKey) -> bool {
        self.windows.get(&w).is_some_and(Window::is_stale)
    }

    /// Whether `w` shows rows that may miss messages or changes, at the live
    /// tail, and nothing is reading them.
    pub fn is_behind(&self, w: WindowKey) -> bool {
        self.windows.get(&w).is_some_and(|win| {
            !win.fetching
                && !(win.needs_fetch && win.rows.is_empty())
                && !win.detached()
                && (win.coverage != Coverage::Whole || win.unseen_changes)
        })
    }

    /// `w` shows old history and the reader wants the present, which nothing
    /// can read now: the next connection does.
    pub fn owe_present(&mut self, w: WindowKey) {
        if let Some(win) = self.windows.get_mut(&w).filter(|win| win.detached()) {
            win.needs_fetch = true;
        }
    }

    /// Whether no revalidation of `w` has completed since it opened, or one
    /// is owed since.
    pub fn needs_fetch(&self, w: WindowKey) -> bool {
        self.windows.get(&w).is_some_and(|win| win.needs_fetch)
    }

    /// The oldest message `w` holds.
    pub fn oldest_row(&self, w: WindowKey) -> Option<MessageId> {
        let win = self.windows.get(&w)?;
        win.rows.first_key_value().map(|(id, _)| *id)
    }

    /// The newest known id of `w`.
    pub fn newest(&self, w: WindowKey) -> Option<MessageId> {
        self.windows.get(&w).and_then(Window::newest)
    }

    /// A read of `w` landed. When it reached the end, what the window shows
    /// is what there is: the newest message heard of before it and not in it
    /// was deleted, and one in it that nobody told of is new. In a DM every
    /// message is told.
    pub(super) fn end_was_read(
        read: &mut ReadTracker,
        me: Option<&Me>,
        w: WindowKey,
        win: &Window,
        heard: Option<MessageId>,
        newest_fetched: Option<MessageId>,
    ) -> Option<DeltaKind> {
        if win.newer != HistoryEdge::End {
            return None;
        }
        if let Some(heard) = heard
            && newest_fetched.is_none_or(|n| heard > n)
        {
            read.missing(w.0, heard);
        }
        let me = me.filter(|_| !win.dm)?.id;
        let rows = win.rows.iter().map(|(id, row)| (*id, row.author == me));
        read.found(w.0, rows)
    }

    /// The window as a snapshot followed by its history edges: what a view
    /// gets when it opens a window (4.8: edges come with the first snapshot).
    pub fn snapshot_with_edges(&self, w: WindowKey, rev: Rev) -> Vec<DeltaKind> {
        let mut out = vec![self.snapshot(w, rev)];
        if let Some(win) = self.windows.get(&w) {
            out.push(win.edges(w));
        }
        out
    }

    /// Whether `w` holds nothing because its first read failed.
    pub fn first_read_failed(&self, w: WindowKey) -> bool {
        self.windows
            .get(&w)
            .is_some_and(|win| win.rows.is_empty() && win.older == HistoryEdge::Failed)
    }

    /// The whole window as a snapshot delta, outbox echoes last.
    pub fn snapshot(&self, w: WindowKey, rev: Rev) -> DeltaKind {
        let mut rows: Vec<Arc<MessageRow>> = Vec::new();
        let mut stale = true;
        if let Some(win) = self.windows.get(&w) {
            rows.extend(win.rows.values().cloned());
            stale = win.stale;
        }
        rows.extend(echo_rows(&self.outbox, self.me.as_ref(), w));
        DeltaKind::WindowSnapshot {
            window: w,
            rev,
            rows: rows.into(),
            stale,
        }
    }
}
