//! Advanced > Activity (UI-235): sharing the song that plays, and the media
//! players of this computer, each to hide. Rules and wording as the current
//! client's (J3vb/OwnCord
//! `Client/src/features/settings/MusicActivityRows.ts`).

use std::rc::Rc;

use gpui::{AnyElement, App, Context, Entity, ParentElement as _, Styled as _, Subscription, div};
use owncord_client::players::PlayerRow;
use owncord_client::settings::registry;
use owncord_services::MusicDesk;
use owncord_ui::{Key, Text, Theme};

use crate::activity::{ShownRow, now_note, seen_list, take_up};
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
    /// What plays, for under the share switch, and the list.
    pub(crate) fn parts(
        &mut self,
        cx: &mut Context<Self>,
    ) -> (Option<AnyElement>, Option<AnyElement>) {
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

    fn list(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let players = self.desk.as_ref()?.read(cx).store().rows();
        let rows = players.into_iter().map(|player| Self::row(player, cx));
        let rows = rows.collect();
        let says = [
            Key::YourPlayers,
            Key::YourPlayersDesc,
            Key::YourPlayersEmpty,
        ];
        Some(seen_list(says, rows, None, cx))
    }

    fn row(row: PlayerRow, cx: &mut Context<Self>) -> AnyElement {
        let id = row.id.clone();
        let show: SetSwitch<Self> = Rc::new(move |this, on, cx| {
            if let Some(desk) = &this.desk {
                desk.read(cx).store().set_hidden(&id, !on);
                cx.notify();
            }
        });
        let t = Theme::of(cx);
        let says = div().text_size(t.text.xs).text_color(t.colors.text_muted);
        let says = says.child(Text::new(Key::GameShow).resolve());
        let row = ShownRow {
            name: format!("player-{}", row.id),
            title: row.name,
            about: None,
            shown: !row.hidden,
            buttons: [Some(says), None],
        };
        row.draw(show, cx)
    }
}
