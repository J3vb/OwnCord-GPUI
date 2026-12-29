//! Messages from the server: new, edited, deleted and their link previews.

use super::window::edit_row;
use super::*;
use crate::delta::{DeltaKind, Rev, WindowKey};
use crate::outbox::Ack;
use crate::rows::{CardOffer, MessageKey, MessageRow};
use owncord_proto::MessageId;
use owncord_proto::payloads::{ChatDeleted, ChatEdited, ChatMessage, MessageLinkPreviews};
use std::sync::Arc;

/// How a `chat_message` came.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Arrival {
    /// In a resume's replay, which leaves out `mention_count`: a mention in
    /// it counts here.
    pub replayed: bool,
    /// For a window off screen that is not a DM: messages before it may not
    /// have come, and the window is read when it is opened.
    pub hidden: bool,
}

/// Where a live row went.
pub(super) enum Placed {
    /// Into the rows: whether it went to the end, and the deltas for rows it
    /// pushed out.
    Rows {
        at_end: bool,
        unloaded: Vec<DeltaKind>,
    },
    /// The window is detached: held until it reattaches.
    Held,
    /// Nowhere: it belongs to history that is not loaded, and comes with its
    /// page.
    Unread,
}

impl DomainState {
    // ----- messages -------------------------------------------------------

    /// Places a delivered live row, keeping the cap: into the rows, or held
    /// while the window is detached from the live tail.
    pub(super) fn insert_row(
        win: &mut Window,
        w: WindowKey,
        row: Arc<MessageRow>,
        id: MessageId,
    ) -> Placed {
        if win.detached() {
            win.held_live.insert(id, row);
            while win.held_live.len() > HELD_LIVE_ROWS {
                if let Some((gone, _)) = win.held_live.pop_first() {
                    win.held_dropped = win.held_dropped.max(Some(gone));
                }
            }
            return Placed::Held;
        }
        // Below rows whose older history is not loaded: the next page would
        // start under it and leave out everything between.
        if win.older != HistoryEdge::End && win.rows.keys().next().is_some_and(|first| id < *first)
        {
            // The running read may have been answered before this message.
            if win.fetching {
                win.hint(id);
            }
            return Placed::Unread;
        }
        let at_end = win.rows.keys().next_back().is_none_or(|last| *last < id);
        win.rows.insert(id, row);
        let was = win.older;
        let keys = win.evict_oldest();
        let mut unloaded = Vec::new();
        if !keys.is_empty() {
            unloaded.push(DeltaKind::MessagesUnloaded { window: w, keys });
        }
        if win.older != was {
            unloaded.push(win.edges(w));
        }
        Placed::Rows { at_end, unloaded }
    }

    /// `chat_message`, live and for a window on screen.
    pub fn apply_chat_message(&mut self, m: &ChatMessage, rev: Rev) -> Vec<DeltaKind> {
        self.apply_message(m, Arrival::default(), rev)
    }

    /// `chat_message`: the author stops typing there, and the row goes to
    /// its window. A message the window already holds (a replay) is older
    /// than any typing shown now, so it leaves typing alone.
    pub fn apply_message(&mut self, m: &ChatMessage, arrival: Arrival, rev: Rev) -> Vec<DeltaKind> {
        let mention = arrival.replayed && self.mentions_viewer(m);
        let known = self
            .windows
            .get(&WindowKey(m.channel_id))
            .is_some_and(|w| w.rows.contains_key(&m.id));
        let mut out = if known {
            Vec::new()
        } else {
            self.typing.stopped(m.channel_id, m.user.id)
        };
        out.extend(self.chat_message_rows(m, arrival, rev));
        let me = self.me.as_ref().map(|me| me.id);
        self.note_behind(m.channel_id);
        out.extend(self.read.message(m, me, mention));
        out.extend(self.read_sync());
        if self.dms.message(m) {
            out.push(DeltaKind::DmsChanged {
                dms: self.dms.list(),
            });
        }
        out
    }

    /// Whether `m` names the viewer, a role of theirs or everyone. `@here`
    /// is left out: it only reaches who was online when it was sent.
    fn mentions_viewer(&self, m: &ChatMessage) -> bool {
        let Some(me) = self.me.as_ref().map(|me| me.id) else {
            return false;
        };
        let roles = self.members.get(me).map(|row| &*row.role_ids);
        !self.is_blocked(m.user.id)
            && (m.mentions.contains(&me)
                || (m.mention_roles.iter()).any(|r| roles.is_some_and(|mine| mine.contains(r)))
                || (m.mentions_everyone && !m.mentions_here))
    }

    fn chat_message_rows(&mut self, m: &ChatMessage, arrival: Arrival, rev: Rev) -> Vec<DeltaKind> {
        let w = WindowKey(m.channel_id);
        let mine = self.me.as_ref().is_some_and(|me| me.id == m.user.id);
        let clock_offset_ms = self.clock_offset_ms;
        let Some(win) = self.windows.get_mut(&w) else {
            if mine {
                let _ = self.outbox.acknowledge(m.client_message_id, None, m.id);
            }
            return Vec::new();
        };
        let mut row = MessageRow::on_our_clock(m, clock_offset_ms);
        win.keep_newer_poll(m.id, &mut row);
        // The delete of what it answers can arrive before it.
        win.redact_deleted_parent(&mut row);
        let row = Arc::new(row);
        let known = win.rows.get(&m.id).cloned();
        // The echo is reconciled whether or not history already brought the
        // row in.
        let ack = if mine {
            self.outbox.acknowledge(m.client_message_id, None, m.id)
        } else {
            Ack::Unknown
        };
        let Some(win) = self.windows.get_mut(&w) else {
            return Vec::new();
        };
        if let Some(existing) = known {
            let unchanged = *existing == *row;
            let row = if unchanged {
                existing
            } else {
                win.rows.insert(m.id, Arc::clone(&row));
                row
            };
            return match ack {
                Ack::Reconciled { local, .. } => vec![DeltaKind::EchoReconciled {
                    window: w,
                    local,
                    row,
                }],
                Ack::AlreadyAcked | Ack::Unknown if unchanged => Vec::new(),
                Ack::AlreadyAcked | Ack::Unknown => {
                    vec![DeltaKind::MessageReplaced { window: w, row }]
                }
            };
        }
        // A window off screen takes no new row: what it missed would lie
        // between this one and the rows it holds, and nothing would tell. A
        // message just sent stays, since sending reads up to it.
        let skipped =
            arrival.hidden && (arrival.replayed || !mine) && !win.held_live.contains_key(&m.id);
        let placed = if skipped {
            Placed::Unread
        } else {
            Self::insert_row(win, w, Arc::clone(&row), m.id)
        };
        let unloaded = match placed {
            Placed::Held | Placed::Unread => {
                // The row is not on screen; its echo goes.
                return match ack {
                    Ack::Reconciled { local, .. } => vec![DeltaKind::MessageRemoved {
                        window: w,
                        key: MessageKey::Local(local),
                    }],
                    Ack::AlreadyAcked | Ack::Unknown => Vec::new(),
                };
            }
            Placed::Rows { at_end: false, .. } => return vec![self.snapshot(w, rev)],
            Placed::Rows { unloaded, .. } => unloaded,
        };
        let mut out: Vec<DeltaKind> = match ack {
            Ack::Reconciled { local, .. } => vec![DeltaKind::EchoReconciled {
                window: w,
                local,
                row,
            }],
            Ack::AlreadyAcked | Ack::Unknown => vec![DeltaKind::MessagesAppended {
                window: w,
                rows: vec![row],
            }],
        };
        out.extend(unloaded);
        out
    }

    /// `chat_edited`.
    pub fn apply_chat_edited(&mut self, e: &ChatEdited) -> Vec<DeltaKind> {
        let mut out = self.chat_edited_rows(e);
        if self.dms.edited(e) {
            out.push(DeltaKind::DmsChanged {
                dms: self.dms.list(),
            });
        }
        out
    }

    fn chat_edited_rows(&mut self, e: &ChatEdited) -> Vec<DeltaKind> {
        let w = WindowKey(e.channel_id);
        let Some(win) = self.windows.get_mut(&w) else {
            return Vec::new();
        };
        let pins_stale = win.maybe_pinned(e.message_id);
        win.remember(RecentChange::Edit(Arc::new(e.clone())));
        if let Some(held) = win.held_live.get_mut(&e.message_id) {
            let mut row = (**held).clone();
            edit_row(&mut row, e);
            *held = Arc::new(row);
        }
        let mut out = Vec::new();
        if let Some(old) = win.rows.get(&e.message_id) {
            let mut row = (**old).clone();
            edit_row(&mut row, e);
            if row != **old {
                let row = Arc::new(row);
                win.rows.insert(e.message_id, Arc::clone(&row));
                out.push(DeltaKind::MessageReplaced { window: w, row });
            }
        }
        // Replies to it show the new text.
        out.extend(win.refresh_replies_to(w, e.message_id, &e.content));
        if pins_stale {
            out.push(DeltaKind::PinsChanged {
                channel: e.channel_id,
            });
        }
        out
    }

    /// `message_link_previews`: replaces a loaded or held row's cards unless
    /// it holds cards for a newer text; a frame for a message not loaded is
    /// only remembered for a page read already running.
    pub fn apply_message_link_previews(&mut self, f: &MessageLinkPreviews) -> Vec<DeltaKind> {
        let w = WindowKey(f.channel_id);
        let Some(win) = self.windows.get_mut(&w) else {
            return Vec::new();
        };
        win.remember(RecentChange::Cards(Arc::new(f.clone())));
        if let Some(held) = win.held_live.get_mut(&f.message_id) {
            let mut row = (**held).clone();
            if row
                .link_cards
                .offer(&f.content_version, &f.link_previews)
                .stored()
            {
                *held = Arc::new(row);
            }
        }
        let Some(old) = win.rows.get(&f.message_id) else {
            return Vec::new();
        };
        let mut row = (**old).clone();
        // A version-only change is stored without a redraw, so a late frame
        // built for an older version cannot bring old cards back.
        let offer = row.link_cards.offer(&f.content_version, &f.link_previews);
        if !offer.stored() {
            return Vec::new();
        }
        let row = Arc::new(row);
        win.rows.insert(f.message_id, Arc::clone(&row));
        if offer == CardOffer::Changed {
            vec![DeltaKind::MessageReplaced { window: w, row }]
        } else {
            Vec::new()
        }
    }

    /// `chat_deleted`.
    pub fn apply_chat_deleted(&mut self, d: &ChatDeleted) -> Vec<DeltaKind> {
        let w = WindowKey(d.channel_id);
        let mut out = Vec::new();
        self.read.gone(d.channel_id, d.message_id);
        out.extend(self.read.mention_deleted(d.channel_id, d.message_id));
        if self.dms.contains(d.channel_id) {
            out.extend(self.read.dm_message_deleted(d.channel_id, d.message_id));
        }
        if self.dms.deleted(d.channel_id, d.message_id) {
            self.dm_list_stale = true;
            out.push(DeltaKind::DmsChanged {
                dms: self.dms.list(),
            });
        }
        let Some(win) = self.windows.get_mut(&w) else {
            return out;
        };
        if win.fetching && win.deleted_during_fetch.len() < MAX_DELETES_DURING_FETCH {
            win.deleted_during_fetch.push_back(d.message_id);
        }
        let pins_stale = win.maybe_pinned(d.message_id);
        let told = win.recent_deletes.contains(&d.message_id);
        win.remember_delete(d.message_id);
        win.thinned = true;
        win.held_live.remove(&d.message_id);
        // Also for a row that is not loaded: a thread, a reply being written
        // or the Media window may show the message.
        if win.rows.remove(&d.message_id).is_some() || !told {
            out.push(DeltaKind::MessageRemoved {
                window: w,
                key: MessageKey::Server(d.message_id),
            });
        }
        // Replies to it now say the original was deleted.
        out.extend(win.redact_replies_to(w, d.message_id));
        if pins_stale {
            out.push(DeltaKind::PinsChanged {
                channel: d.channel_id,
            });
        }
        out.extend(self.read_sync());
        out
    }
}
