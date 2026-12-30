//! The Import button of the import card (UI-34): the current client's data is
//! read in full now, off the UI thread.

use gpui::{Context, Window};
use owncord_ui::import_card::{ImportCard, ImportDone, ImportRowState};

use super::ConnectView;

impl ConnectView {
    /// Import: the card's buttons wait, then the servers join the list and
    /// the card shows the result. It goes on when this screen closes.
    pub fn import_now(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.flow.is_busy() || self.importing {
            return;
        }
        self.importing = true;
        let import = self.backend.import_now(cx);
        cx.spawn_in(window, async move |this, cx| {
            let done = import.await;
            this.update_in(cx, |v, window, cx| v.imported(done, window, cx))
                .ok();
        })
        .detach();
        cx.notify();
    }

    fn imported(&mut self, done: Option<ImportDone>, window: &mut Window, cx: &mut Context<Self>) {
        self.importing = false;
        let Some(done) = done else {
            self.import_card = ImportCard::Hidden;
            cx.notify();
            return;
        };
        self.servers = self.backend.saved_servers();
        let first = done
            .rows
            .iter()
            .find(|(_, s)| *s == ImportRowState::Imported)
            .map(|(s, _)| s.key.to_string());
        // Only an untouched form takes the first imported server.
        let untouched = self.host.value(cx).is_empty() && self.username.value(cx).is_empty();
        if self.selected.is_none()
            && untouched
            && !self.flow.is_busy()
            && let Some(key) = first
        {
            self.pick_server(&key, window, cx);
        }
        // The new rows get their health line now, not at the next round.
        for (server, state) in &done.rows {
            if *state == ImportRowState::Imported {
                self.check_one(server.key.to_string(), server.address.to_string(), cx);
            }
        }
        self.import_card = ImportCard::Done(done);
        cx.notify();
    }
}
