//! What the people in a voice channel do beside the call: the line under
//! their name in the channel list (UI-182). The rule is that of J3vb/OwnCord
//! (AGPL-3.0) `Client/src/features/members/listeningLine.ts`: the game, else
//! the song.

use std::collections::HashMap;
use std::sync::Arc;

use owncord_client::types::{ChannelId, UserId};

use crate::channels::tree::{Doing, VoiceParticipant};
use crate::people::members::Member;

/// Takes what each of `people` does from the member list.
pub(crate) fn fill(people: &mut HashMap<ChannelId, Vec<VoiceParticipant>>, members: &[Member]) {
    let mut doing: HashMap<UserId, Doing> = (members.iter())
        .filter_map(|m| Some((m.user, of(m)?)))
        .collect();
    for p in people.values_mut().flatten() {
        p.doing = doing.remove(&p.user);
    }
}

fn of(m: &Member) -> Option<Doing> {
    let game = m.presence.activity.as_ref();
    let song = m.presence.listening.as_ref();
    (game.map(|g| Doing::Game(Arc::clone(&g.name))))
        .or_else(|| song.map(|s| Doing::Song(Arc::clone(&s.title))))
}
