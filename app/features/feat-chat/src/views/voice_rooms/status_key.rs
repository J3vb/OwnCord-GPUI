//! A voice channel's status line among the rows of the sidebar: what names it
//! there, and how high it makes the channel's row.

use gpui::{App, ElementId};
use owncord_client::types::{ChannelId, ChannelRow, SessionId};

use super::super::shell::ServerShell;

/// Names the status line of voice channel `row` among the rows the keyboard
/// goes through, while the user may write it.
pub(in super::super) fn of(
    shell: &ServerShell,
    session: SessionId,
    row: &ChannelRow,
    cx: &App,
) -> Option<ElementId> {
    let e = shell.rooms.editing.as_ref();
    let writing = e.is_some_and(|e| e.channel == row.id && e.session == session);
    let may = !writing && shell.room_info(session, row, cx).can_set_status;
    may.then(|| id(row.id).into())
}

/// How many lines the status of voice channel `row` takes: a second one has
/// the hint while it is being written.
pub(in super::super) fn lines(
    shell: &ServerShell,
    session: SessionId,
    row: &ChannelRow,
    cx: &App,
) -> usize {
    let info = shell.room_info(session, row, cx);
    if info.can_set_status && shell.rooms.writes(row.id) {
        return 2;
    }
    usize::from(info.can_set_status || !info.status.is_empty())
}

impl super::Rooms {
    /// Whether the status of `channel` is being written.
    pub(in super::super) fn writes(&self, channel: ChannelId) -> bool {
        self.editing.as_ref().is_some_and(|e| e.channel == channel)
    }
}

pub(super) fn id(channel: ChannelId) -> (&'static str, u64) {
    ("voice-room-status", channel.get().unsigned_abs())
}
