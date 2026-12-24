//! The viewer's own status where the rest of the app reads it.

use super::super::Task;
use crate::session::LiveAlert;

impl Task {
    /// The server refused a status: what it holds shows again, and the user
    /// hears of a choice that did not take.
    pub(in super::super) fn own_status_refused(&mut self) {
        self.show_own_status();
        if self.presence.take_refusal() {
            self.alert(LiveAlert::StatusRefused);
        }
    }

    /// Puts the status this device shows for the viewer in their member
    /// row, where every view reads it.
    pub(in super::super) fn show_own_status(&mut self) {
        let row = self.domain.me().map(|m| m.id).and_then(|me| {
            let row = self.domain.members().presence(me)?;
            Some((me, crate::rows::PresenceRow::clone(row)))
        });
        if let Some((me, mut row)) = row
            && let Some(own) = self.presence.own()
        {
            let before = row.clone();
            row.status = own;
            row.until_ms = self.presence.timer().map(|t| t.until_ms);
            row.custom_until_ms = self.presence.clears_at(row.custom_status.as_deref());
            if row == before {
                return self.calls_changed(Vec::new(), Vec::new());
            }
            let d = self.domain.members_mut().set_presence(me, row);
            self.emit(d);
        }
        self.calls_changed(Vec::new(), Vec::new());
    }
}
