//! Advanced > Activity (UI-235): sharing the song that plays, and the media
//! players of this computer, each to hide. Rules and wording as the current
//! client's (J3vb/OwnCord
//! `Client/src/features/settings/MusicActivityRows.ts`).

use std::rc::Rc;

use gpui::{AnyElement, App, Context, Entity, Subscription, Window};
use owncord_client::players::PlayerRow;
use owncord_client::settings::registry;
use owncord_services::MusicDesk;
use owncord_ui::{Key, Text};

use crate::activity::{ShowSwitches, ShownRow, note, now_note, take_up};
use crate::controls::SetSwitch;
use crate::pages::{Setting, section};

/// Sharing the song.
pub(crate) const SHARE: Setting =
    Setting::noted(registry::SHARE_MUSIC, Key::ShareMusic, Key::ShareMusicDesc);

/// The list, for the Advanced page.
#[derive(Default)]
pub struct YourPlayers {
    desk: Option<Entity<MusicDesk>>,
    switches: ShowSwitches,
    changes: Option<Subscription>,
}

impl YourPlayers {
    /// What plays, for under the share switch, and the list.
    pub(crate) fn parts(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> (Option<AnyElement>, Option<AnyElement>) {
        take_up(&mut self.desk, &mut self.changes, MusicDesk::get, cx);
        (self.now(cx), self.list(window, cx))
    }

    fn now(&self, cx: &App) -> Option<AnyElement> {
        let now = self.desk.as_ref()?.read(cx).now(cx)?.map(|song| {
            Text::new(Key::SongDetected)
                .arg("title", song.title)
                .arg("player", song.player)
        });
        now_note("music", now, Key::SongNone, Key::SongServerOff, cx)
    }

    fn list(&mut self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let players = self.desk.as_ref()?.read(cx).store().rows();
        let mut rows = vec![note(Text::new(Key::YourPlayersDesc), cx)];
        if players.is_empty() {
            rows.push(note(Text::new(Key::YourPlayersEmpty), cx));
        }
        for player in players {
            rows.push(self.row(player, window, cx));
        }
        Some(section(Key::YourPlayers, rows, cx))
    }

    fn row(&mut self, row: PlayerRow, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let id = row.id.clone();
        let show: SetSwitch<Self> = Rc::new(move |this, on, cx| {
            if let Some(desk) = &this.desk {
                desk.read(cx).store().set_hidden(&id, !on);
                cx.notify();
            }
        });
        let row = ShownRow {
            name: format!("player-{}", row.id),
            title: row.name,
            about: None,
            shown: !row.hidden,
            buttons: Vec::new(),
        };
        row.draw(&mut self.switches, show, window, cx)
    }
}
