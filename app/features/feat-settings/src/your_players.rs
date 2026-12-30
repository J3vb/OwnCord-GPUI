//! Advanced > Activity (UI-235): sharing the song that plays, and the media
//! players of this computer, each to hide. Rules and wording as the current
//! client's (J3vb/OwnCord
//! `Client/src/features/settings/MusicActivityRows.ts`).

use std::rc::Rc;

use gpui::{AnyElement, App, Context, Entity, Subscription};
use owncord_client::players::PlayerRow;
use owncord_client::settings::registry;
use owncord_services::MusicDesk;
use owncord_ui::{Key, Text};

use crate::activity::{ShownRow, list_head, now_note, take_up};
use crate::controls::SetSwitch;
use crate::pages::Setting;

/// Sharing the song.
pub(crate) const SHARE: Setting =
    Setting::noted(registry::SHARE_MUSIC, Key::ShareMusic, Key::ShareMusicDesc);

/// The list, for the Advanced page.
#[derive(Default)]
pub struct YourPlayers {
    desk: Option<Entity<MusicDesk>>,
    changes: Option<Subscription>,
}

impl YourPlayers {
    /// What plays, for under the share switch, and the rows of the list.
    pub(crate) fn parts(
        &mut self,
        cx: &mut Context<Self>,
    ) -> (Option<AnyElement>, Vec<AnyElement>) {
        take_up(&mut self.desk, &mut self.changes, MusicDesk::get, cx);
        (self.now(cx), self.list(cx))
    }

    fn now(&self, cx: &App) -> Option<AnyElement> {
        let now = self.desk.as_ref()?.read(cx).now(cx)?.map(|song| {
            Text::new(Key::SongDetected)
                .arg("title", song.title)
                .arg("player", song.player)
        });
        now_note("music", now, Key::SongNone, Key::SongServerOff, cx)
    }

    fn list(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(desk) = &self.desk else {
            return Vec::new();
        };
        let players = desk.read(cx).store().rows();
        let empty = players.is_empty().then_some(Key::YourPlayersEmpty);
        let head = list_head(Key::YourPlayers, Key::YourPlayersDesc, empty, cx);
        let rows = players.into_iter().map(|player| Self::row(player, cx));
        std::iter::once(head).chain(rows).collect()
    }

    fn row(row: PlayerRow, cx: &mut Context<Self>) -> AnyElement {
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
            buttons: [None, None],
        };
        row.draw(show, cx)
    }
}
