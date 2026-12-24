//! Who stands under each voice channel of the server on screen.

use std::collections::HashMap;
use std::sync::Arc;

use gpui::App;
use owncord_client::types::{SessionId, UserId};

use super::ViewModels;
use crate::call::roster::VoiceRoster;
use crate::channels::voice_doing;

impl ViewModels {
    /// Who is in the voice channels of `session`; `None` until the server
    /// told.
    pub(super) fn roster(&self, session: SessionId) -> Option<&VoiceRoster> {
        self.kept.get(&session)?.roster.as_ref()
    }

    /// Rebuilds the tree's voice participants from its session's roster,
    /// the member names and who speaks in the held call; a session with no
    /// roster has nobody in voice. Returns whether the tree changed (the
    /// caller notifies).
    pub(super) fn refresh_voice(&mut self, cx: &mut App) -> bool {
        let Some(session) = self.shown_tree.read(cx).session() else {
            return false;
        };
        let people = match self.roster(session) {
            Some(roster) => {
                let members = self.shown_members.read(cx);
                let known = members.session() == Some(session);
                let name = |u: UserId| {
                    known
                        .then(|| members.member(u))
                        .flatten()
                        .map(|m| Arc::clone(&m.name))
                };
                let speaking = self.voice.read(cx).speaking(session);
                let mut people = roster.participants(name, &speaking);
                if known {
                    voice_doing::fill(&mut people, members);
                }
                let identity = self.voice.read(cx).identity(session);
                let me = self.me(session, cx);
                if let Some(here) = identity.channel().and_then(|c| people.get_mut(&c)) {
                    let playing = self.playing(session, cx);
                    let heard = self.call_grid.read(cx).hears_in(session);
                    for p in here {
                        p.music = playing.contains(&p.user);
                        p.heard = p.music && heard == Some(p.user);
                        p.shield = identity.shield(p.user, me);
                    }
                }
                people
            }
            None => HashMap::new(),
        };
        let kept = self.kept.get(&session);
        let rooms = kept.map(|k| Arc::clone(&k.rooms)).unwrap_or_default();
        self.shown_tree
            .update(cx, |t, _| t.set_voice(people) | t.set_voice_rooms(rooms))
    }
}
