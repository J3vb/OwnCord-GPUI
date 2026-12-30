//! The tiles in the panel of a DM's call: which panel has them, and who is
//! wanted there.

use std::sync::Arc;

use gpui::App;
use owncord_client::types::{DmPeer, UserId};

use super::ViewModels;
use crate::call::dm_calls::DmCallView;
use crate::call::grid::{Attendance, CallPerson};

/// Which panel of a DM's call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DmPane {
    /// The one above the main pane's messages.
    Main,
    /// The one in the DM popup.
    Popup,
}

impl ViewModels {
    /// The panel that shows the tiles of the DM call the user is in: one that
    /// is on the screen, while somebody shows video or shares music. The main
    /// pane's has none while it is folded. Whether the window has room for them
    /// is the view's to know.
    pub fn dm_tiles(&self, cx: &App) -> Option<DmPane> {
        let (session, dm) = self.voice.read(cx).place()?;
        let grid = self.call_grid.read(cx);
        let n = self.navigator.read(cx);
        if !grid.anything_shared()
            || grid.out()
            || n.session() != Some(session)
            || n.settings().is_some()
            || !self.direct.read(cx).is_dm(session, dm)
        {
            return None;
        }
        if n.main_channel_shown() == Some(dm) {
            (!grid.folded()).then_some(DmPane::Main)
        } else {
            (n.open_dm() == Some(dm)).then_some(DmPane::Popup)
        }
    }

    /// Who is not in the DM call the user is in: those it rings at, and the
    /// others of a group.
    pub(super) fn wanted_in_call(&self, cx: &App) -> Vec<CallPerson> {
        let Some((session, channel)) = self.voice.read(cx).place() else {
            return Vec::new();
        };
        let direct = self.direct.read(cx);
        let Some(dm) = direct.entry(session, channel) else {
            return Vec::new();
        };
        let (here, ringing): (Vec<UserId>, Arc<[UserId]>) = match self.dm_call(session, channel, cx)
        {
            DmCallView::Outgoing { pending, .. } => (Vec::new(), pending),
            DmCallView::Connected { others, .. } => (others, Arc::default()),
            DmCallView::Unanswered(_) => Default::default(),
            _ => return Vec::new(),
        };
        let wanted = |p: &&DmPeer| !here.contains(&p.id);
        (dm.row.peers.iter().filter(wanted))
            .filter_map(|p| {
                let there = if ringing.contains(&p.id) {
                    Attendance::Ringing
                } else {
                    dm.row.is_group.then_some(Attendance::Absent)?
                };
                let name = if p.display_name.is_empty() {
                    &p.username
                } else {
                    &p.display_name
                };
                Some(CallPerson {
                    user: p.id,
                    name: Arc::clone(name),
                    avatar: self.avatar_of(session, p.id, cx),
                    game: None,
                    there,
                    me: false,
                    speaking: false,
                    muted: false,
                    deafened: false,
                    camera: false,
                    live: false,
                    music: false,
                    blocked: false,
                })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests;
