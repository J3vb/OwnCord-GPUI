//! Voice as the server tells it: the roster, the announced keys and who watches.

use super::*;
use crate::delta::DeltaKind;
use owncord_proto::payloads::{VoiceE2eeAnnounceIn, VoiceStateRow, VoiceWatching};
use owncord_proto::{ChannelId, UserId};
use std::sync::Arc;

/// The rows of the voice roster, by user id. They change through `edit` only,
/// so that nobody has to look through them to know whether they did.
#[derive(Debug, Default)]
pub(super) struct Roster {
    rows: BTreeMap<UserId, VoiceStateRow>,
    edited: bool,
}

impl Roster {
    pub(super) fn edit(&mut self) -> &mut BTreeMap<UserId, VoiceStateRow> {
        self.edited = true;
        &mut self.rows
    }
}

impl std::ops::Deref for Roster {
    type Target = BTreeMap<UserId, VoiceStateRow>;

    fn deref(&self) -> &Self::Target {
        &self.rows
    }
}

impl DomainState {
    /// Whether the voice roster may have changed since the last call.
    pub fn take_voice_edited(&mut self) -> bool {
        std::mem::take(&mut self.voice.edited)
    }

    /// The voice roster: who is in which voice channel.
    pub fn voice_roster(&self) -> Vec<VoiceStateRow> {
        self.voice_rows().cloned().collect()
    }

    /// The rows of the voice roster, by user id.
    pub fn voice_rows(&self) -> impl Iterator<Item = &VoiceStateRow> {
        self.voice.values()
    }

    /// The stored announces of peers still in the channel they announced
    /// in, each with its identity key filled in
    /// ([`DomainState::voice_announce_with_identity`]).
    pub fn voice_keys(&self) -> Vec<Arc<VoiceE2eeAnnounceIn>> {
        self.voice_keys
            .values()
            .map(|(_, a)| self.voice_announce_with_identity(a))
            .collect()
    }

    /// The identity key filled into each stored announce that carries none
    /// of its own, by peer.
    pub fn voice_identity_fills(&self) -> Vec<(UserId, Option<String>)> {
        self.voice_keys
            .iter()
            .filter(|(_, (_, a))| a.identity_public_key.is_none())
            .map(|(u, (_, a))| {
                let filled = self.voice_announce_with_identity(a);
                (*u, filled.identity_public_key.clone())
            })
            .collect()
    }

    /// The stored announce of `user`, identity key filled in.
    pub fn voice_key_of(&self, user: UserId) -> Option<Arc<VoiceE2eeAnnounceIn>> {
        self.voice_keys
            .get(&user)
            .map(|(_, a)| self.voice_announce_with_identity(a))
    }

    /// `announce` as the voice engine verifies it: an announce without its
    /// own `identity_public_key` gets the member's published key, as the
    /// protocol's verify rule says. A key the announce carries is kept, and
    /// so is an announce whose member has none (or one past the server's
    /// limits). Filled when read, so a key published after the announce is
    /// used by the next resync.
    pub fn voice_announce_with_identity(
        &self,
        announce: &Arc<VoiceE2eeAnnounceIn>,
    ) -> Arc<VoiceE2eeAnnounceIn> {
        if announce.identity_public_key.is_some() {
            return Arc::clone(announce);
        }
        let Some(key) = self
            .members
            .get(announce.user_id)
            .and_then(|m| m.identity_public_key.as_deref())
        else {
            return Arc::clone(announce);
        };
        let mut filled = (**announce).clone();
        filled.identity_public_key = Some(key.to_owned());
        if filled.within_limits() {
            Arc::new(filled)
        } else {
            Arc::clone(announce)
        }
    }

    // ----- voice roster ---------------------------------------------------

    /// The voice channel `user` is in, as the roster shows it.
    pub fn voice_channel_of(&self, user: UserId) -> Option<ChannelId> {
        self.voice.get(&user).map(|v| v.channel_id)
    }

    /// Who is in the voice channel `channel`.
    pub fn voice_users_in(&self, channel: ChannelId) -> impl Iterator<Item = UserId> + '_ {
        self.voice
            .values()
            .filter(move |v| v.channel_id == channel)
            .map(|v| v.user_id)
    }

    /// `voice_state`. Returns whether the roster changed (then the session
    /// sends [`DomainState::voice_roster_changed`]).
    pub fn apply_voice_state(&mut self, row: &VoiceStateRow) -> bool {
        self.note_voice_join(row);
        self.list_voice_state(row)
    }

    /// The row of somebody who was in the channel when the user joined it:
    /// [`DomainState::apply_voice_state`], but no join.
    pub fn list_voice_state(&mut self, row: &VoiceStateRow) -> bool {
        if self.voice.get(&row.user_id) == Some(row) {
            return false;
        }
        self.voice.edit().insert(row.user_id, row.clone());
        self.retain_voice_keys();
        true
    }

    /// Before `row` is applied: counts it when it brings somebody into a
    /// channel.
    pub(super) fn note_voice_join(&mut self, row: &VoiceStateRow) {
        if self.voice_channel_of(row.user_id) == Some(row.channel_id) {
            return;
        }
        if self.me.as_ref().is_some_and(|me| me.id == row.user_id) {
            self.voice_counts.entered(row.channel_id);
        } else {
            self.voice_counts.joined(row.channel_id);
        }
    }

    /// The whole voice roster as a delta.
    pub fn voice_roster_changed(&self) -> DeltaKind {
        DeltaKind::VoiceRosterChanged {
            roster: self.voice.values().cloned().collect(),
            counts: self.voice_counts.clone(),
        }
    }

    /// `voice_e2ee_announce`, live or from `voice_roster`. Kept only for
    /// another user the roster shows in this user's voice channel; returns
    /// whether it was kept.
    pub fn apply_voice_announce(&mut self, announce: Arc<VoiceE2eeAnnounceIn>) -> bool {
        let Some(me) = self.me.as_ref().map(|m| m.id) else {
            return false;
        };
        let channel_of = |u: &UserId| self.voice.get(u).map(|v| v.channel_id);
        let Some(channel) = channel_of(&announce.user_id)
            .filter(|c| announce.user_id != me && channel_of(&me) == Some(*c))
        else {
            return false;
        };
        self.voice_keys
            .insert(announce.user_id, (channel, announce));
        true
    }

    /// `voice_watching`, live or from `voice_roster`: kept only for another
    /// user in this user's voice channel.
    pub fn apply_voice_watching(&mut self, mut watching: VoiceWatching) {
        let user = watching.user_id;
        let Some(me) = self.me.as_ref().map(|m| m.id).filter(|me| *me != user) else {
            return;
        };
        let channel_of = |u: &UserId| self.voice.get(u).map(|v| v.channel_id);
        if channel_of(&user).is_none() || channel_of(&user) != channel_of(&me) {
            return;
        }
        watching.user_ids.truncate(MAX_WATCHED);
        if watching.user_ids.is_empty() && watching.music_id.is_none() {
            self.voice_watching.remove(&user);
        } else {
            self.voice_watching.insert(user, watching);
        }
    }

    /// The server says it all again after a resume.
    pub fn forget_voice_watching(&mut self) {
        self.voice_watching.clear();
    }

    /// What the peers in this user's voice channel watch and hear.
    pub fn voice_watching(&self) -> Arc<[VoiceWatching]> {
        self.voice_watching.values().cloned().collect()
    }

    /// Drops the keys and the watch sets of peers that left voice or changed
    /// channel, and all of them once this user is out of the channel they
    /// were stored for.
    pub(super) fn retain_voice_keys(&mut self) {
        let mine = self
            .me
            .as_ref()
            .and_then(|m| self.voice.get(&m.id))
            .map(|v| v.channel_id);
        let voice = &self.voice;
        self.voice_keys.retain(|user, (channel, _)| {
            Some(*channel) == mine && voice.get(user).is_some_and(|v| v.channel_id == *channel)
        });
        self.voice_watching
            .retain(|user, _| mine.is_some() && voice.get(user).map(|v| v.channel_id) == mine);
    }

    /// `voice_leave` broadcast. Returns whether the roster changed.
    pub fn apply_voice_left(&mut self, channel: ChannelId, user: UserId) -> bool {
        if self
            .voice
            .get(&user)
            .is_some_and(|v| v.channel_id == channel)
        {
            self.voice.edit().remove(&user);
            self.retain_voice_keys();
            true
        } else {
            false
        }
    }
}
