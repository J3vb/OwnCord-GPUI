//! What a moderator can do to somebody in a voice channel, as entries of that
//! person's own menu: the lines of the volume menu ([`ModeratorLines`])
//! without "Move to", as `appendVoiceRows` in J3vb/OwnCord (AGPL-3.0)
//! `Client/src/features/moderation/memberMenuRows.ts` has them.
//!
//! [`ModeratorLines`]: super::moderator_lines::ModeratorLines

use std::rc::Rc;

use gpui::{App, Entity};
use owncord_services::Person;
use owncord_ui::{Key, MenuItem, Text};
use owncord_viewmodel::ViewModels;

use super::moderator_lines::{VoiceAct, away, offer};
use crate::ChatActions;

/// The entries for `person`; none for the user, for somebody they may not
/// touch, or who is in no voice channel of the server on screen.
pub(super) fn voice_items(
    models: &Entity<ViewModels>,
    chat: &Rc<dyn ChatActions>,
    person: Person,
    cx: &App,
) -> Vec<MenuItem> {
    let Person { session, user } = person;
    let m = models.read(cx);
    if m.servers.read(cx).user(session) == Some(user) {
        return Vec::new();
    }
    let Some(now) = offer(m, session, user, cx).and_then(|(_, offer)| offer.controls) else {
        return Vec::new();
    };
    let off = away(m, session, cx).is_some();
    let acts = [VoiceAct::Mute, VoiceAct::Deafen, VoiceAct::Disconnect];
    let items = acts.map(|act| {
        let (glyph, label) = act.face(now);
        let (models, chat) = (models.downgrade(), Rc::clone(chat));
        let item = MenuItem::new(Text::new(label), move |_, cx| {
            // The menu may stand open while they leave or the right goes.
            let still = models.read_with(cx, |m, cx| {
                away(m, session, cx).is_none().then_some(())?;
                let (row, offer) = offer(m, session, user, cx)?;
                offer.controls?;
                Some(act.action(row.channel_id, user, now))
            });
            if let Ok(Some(action)) = still {
                chat.voice_action(session, action, cx);
            }
        })
        .icon(glyph)
        .detail(off.then(|| Text::new(Key::PersonOffline).resolve()))
        .disabled(off);
        if act == VoiceAct::Disconnect {
            item.danger()
        } else {
            item
        }
    });
    items.into()
}
