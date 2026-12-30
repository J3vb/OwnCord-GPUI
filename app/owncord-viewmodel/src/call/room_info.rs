//! The Room Info block under the member list (UI-66): the server voice
//! channel the user is in.
//!
//! What it says follows J3vb/OwnCord (AGPL-3.0)
//! `Client/src/features/deck/roomInfoModel.ts`.

use std::sync::Arc;

use owncord_client::types::{ChannelKind, UserId, VoiceQuality};

use crate::call::held::VoiceCall;
use crate::call::identity::ShieldKind;
use crate::call::panel::{CallQuality, PanelPhase};
use crate::call::roster::VoiceRoster;
use crate::channels::tree::ChannelTree;

/// What somebody shows besides their voice, in the order it is listed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum StreamKind {
    /// Their screen.
    Screen,
    /// Their camera.
    Camera,
    /// Their music.
    Music,
}

/// The block's content.
#[derive(Clone, PartialEq, Eq)]
pub struct RoomInfo {
    /// The channel's name.
    pub name: Arc<str>,
    /// How many people are in it.
    pub people: usize,
    /// The most it takes; 0 for no limit.
    pub limit: u32,
    /// The microphone's bit rate in kbit/s and the server's name for it.
    pub sound: Option<(u32, VoiceQuality)>,
    /// How the call stands.
    pub phase: PanelPhase,
    /// How many people have no sound because their key is not trusted.
    pub blocked: usize,
    /// How many people's sound arrives and does not decrypt.
    pub not_decrypted: usize,
    /// How many use a new key the user has not confirmed.
    pub new_keys: usize,
    /// The connection, once measured.
    pub quality: Option<CallQuality>,
    /// Round trip in ms.
    pub ping_ms: Option<u32>,
    /// Lost audio in whole percent; 0 under one.
    pub loss_percent: u16,
    /// Who shows what: every screen, then every camera, then all music, by
    /// name. No name is the user.
    pub streams: Vec<(StreamKind, Option<Arc<str>>)>,
}

impl std::fmt::Debug for RoomInfo {
    /// Without the channel's name and those of the people.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RoomInfo")
            .field("people", &self.people)
            .field("limit", &self.limit)
            .field("sound", &self.sound)
            .field("phase", &self.phase)
            .field("blocked", &self.blocked)
            .field("new_keys", &self.new_keys)
            .field("ping_ms", &self.ping_ms)
            .field("loss_percent", &self.loss_percent)
            .field("streams", &self.streams.len())
            .finish_non_exhaustive()
    }
}

/// A bit rate of the server, in kbit/s.
fn kbit(bits: u32) -> u32 {
    bits.saturating_add(500) / 1_000
}

/// The room of `voice`'s call when it is a voice channel of `tree`'s server;
/// `me` is the user there, and `playing` who shares music in it.
pub(crate) fn room_info(
    tree: &ChannelTree,
    roster: &VoiceRoster,
    voice: &VoiceCall,
    me: Option<UserId>,
    playing: &[UserId],
) -> Option<RoomInfo> {
    let (session, channel) = voice.place()?;
    let row = (tree.session() == Some(session))
        .then(|| tree.channel(channel))
        .flatten()
        .filter(|c| c.kind == ChannelKind::Voice)?;
    let link = voice.link();
    let panel = voice.panel(std::time::Instant::now())?;
    let mut streams: Vec<(StreamKind, Option<Arc<str>>)> = Vec::new();
    let identity = voice.identity(session);
    let (mut people, mut blocked, mut new_keys) = (0, 0, 0);
    for r in roster.rows().iter().filter(|r| r.channel_id == channel) {
        people += 1;
        match identity.shield(r.user_id, me).map(|s| s.kind) {
            Some(ShieldKind::Changed) => new_keys += 1,
            Some(ShieldKind::Blocked | ShieldKind::Unverified | ShieldKind::Unknown) => {
                blocked += 1;
            }
            _ => {}
        }
        let name = (Some(r.user_id) != me).then(|| {
            tree.participant_name(r.user_id)
                .cloned()
                .unwrap_or_default()
        });
        let shown = [
            (StreamKind::Screen, r.screenshare),
            (StreamKind::Camera, r.camera),
            (StreamKind::Music, playing.contains(&r.user_id)),
        ];
        streams.extend(
            shown
                .into_iter()
                .filter(|(_, on)| *on)
                .map(|(kind, _)| (kind, name.clone())),
        );
    }
    streams.sort_by_cached_key(|(kind, name)| (*kind, name.as_ref().map(|n| n.to_lowercase())));
    Some(RoomInfo {
        name: Arc::clone(&row.name),
        people,
        limit: row.voice.max_users,
        sound: voice
            .sound()
            .filter(|(bits, _)| *bits > 0)
            .map(|(bits, name)| (kbit(bits), name)),
        phase: panel.phase,
        blocked,
        not_decrypted: panel.not_decrypted,
        new_keys,
        quality: link.as_ref().and_then(|l| l.quality),
        ping_ms: link.as_ref().and_then(|l| l.ping_ms),
        loss_percent: link.map_or(0, |l| l.loss_percent),
        streams,
    })
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;
    use std::time::Duration;

    use gpui::{AppContext as _, TestAppContext};
    use owncord_client::types::{SessionId, SoundShareState};

    use super::*;
    use crate::{TimeZone, ViewModels, fixtures};

    #[gpui::test]
    fn music_is_listed_after_the_screens_and_cameras(cx: &mut TestAppContext) {
        let session = SessionId::new(3).unwrap();
        let models = cx.update(|cx| {
            let models = cx.new(|cx| ViewModels::new(cx, TimeZone::UTC, Rc::new(|_| {})));
            fixtures::load(&models, session, 5, cx);
            fixtures::lounge(&models, session, 4, &[], &[], cx);
            fixtures::call(&models, session, Duration::from_secs(5), cx);
            models
        });
        let kinds = |cx: &mut TestAppContext| {
            let info = models.read_with(cx, |m, cx| m.room_info(cx)).unwrap();
            let streams = info.streams.into_iter();
            streams
                .map(|(kind, name)| (kind, name.is_none()))
                .collect::<Vec<_>>()
        };
        assert!(kinds(cx).is_empty());

        // Without a picture of anybody.
        cx.update(|cx| fixtures::music(&models, SoundShareState::Off, &[2], &[], cx));
        assert_eq!(kinds(cx), [(StreamKind::Music, false)]);

        cx.update(|cx| {
            fixtures::lounge(&models, session, 4, &[1], &[3], cx);
            fixtures::music(&models, SoundShareState::On, &[], &[], cx);
        });
        assert_eq!(
            kinds(cx),
            [
                (StreamKind::Screen, false),
                (StreamKind::Camera, true),
                (StreamKind::Music, true),
            ]
        );
    }

    #[test]
    fn any_bit_rate_of_a_server_reads_in_kbit() {
        assert_eq!(kbit(64_000), 64);
        assert_eq!(kbit(1_499), 1);
        assert_eq!(kbit(1_500), 2);
        assert_eq!(kbit(u32::MAX), 4_294_967);
    }
}
