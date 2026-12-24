//! What a voice channel's row says about it, and what the user may do to
//! somebody in it.
//!
//! The rules follow J3vb/OwnCord (AGPL-3.0)
//! `Client/src/features/channels/voiceRowModel.ts` (`voiceChannelChrome`,
//! `sessionChrome`), `voiceModOptions.ts` (`buildVoiceModOptions`) and
//! `Client/src/features/voice/dragMove.ts` (`canDragVoiceUser`).

use std::sync::Arc;

use owncord_client::types::{ChannelId, ChannelKind, ChannelRow, UserId, VoiceRoom, VoiceStateRow};

use crate::channels::tree::ChannelTree;

/// How long somebody has been in a channel, `m:ss`, or `h:mm:ss` from an
/// hour on.
pub fn session_timer(started_at_ms: i64, now_ms: i64) -> String {
    let s = now_ms.saturating_sub(started_at_ms).max(0) / 1000;
    let (h, m, s) = (s / 3600, s / 60 % 60, s % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// The extras of a voice channel's row.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct VoiceChannelInfo {
    /// Since when somebody has been in it (Unix ms).
    pub started_at_ms: Option<i64>,
    /// The status line; empty for none.
    pub status: Arc<str>,
    /// Who set it.
    pub status_by: Option<UserId>,
    /// People in it and the most it takes, when it has a limit.
    pub people: Option<(usize, u32)>,
    /// The server moves idle people here.
    pub afk: bool,
    /// The user may write the status line: they are in the channel.
    pub can_set_status: bool,
}

impl std::fmt::Debug for VoiceChannelInfo {
    /// Without the status line, which somebody wrote.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VoiceChannelInfo")
            .field("started_at_ms", &self.started_at_ms)
            .field("people", &self.people)
            .field("afk", &self.afk)
            .field("can_set_status", &self.can_set_status)
            .finish_non_exhaustive()
    }
}

/// `row`'s extras. `in_it` says that this device's call is there, `live`
/// that the connection is up.
pub fn voice_channel_info(
    tree: &ChannelTree,
    row: &ChannelRow,
    in_it: bool,
    live: bool,
) -> VoiceChannelInfo {
    let count = tree.voice_participants(row.id).len();
    // An empty channel shows neither: what the last session left behind is
    // not the next one's.
    let room: Option<&VoiceRoom> = (count > 0).then(|| tree.voice_room(row.id)).flatten();
    VoiceChannelInfo {
        started_at_ms: room.and_then(|r| r.started_at_ms),
        status: room.map(|r| Arc::clone(&r.status)).unwrap_or_default(),
        status_by: room.and_then(|r| r.status_by),
        people: (row.voice.max_users > 0).then_some((count, row.voice.max_users)),
        afk: row.voice.afk,
        can_set_status: in_it && live && count > 0,
    }
}

/// What a moderator may do to somebody in a voice channel.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VoiceModeration {
    /// Mute, deafen and disconnect are offered; how they stand now.
    pub controls: Option<ModerationState>,
    /// The channels to move them to, in sidebar order; empty offers none.
    pub move_to: Vec<(ChannelId, Arc<str>)>,
}

/// A moderator's mute and deafen on somebody.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ModerationState {
    /// Muted by a moderator.
    pub muted: bool,
    /// Deafened by a moderator.
    pub deafened: bool,
}

impl VoiceModeration {
    /// Whether anything is offered.
    pub fn is_empty(&self) -> bool {
        self.controls.is_none() && self.move_to.is_empty()
    }
}

/// What the user may do to the person of `target`. The server says per
/// channel, and checks again (rank, timeouts, whether the person may enter
/// the new channel); a channel it said nothing about offers nothing.
pub fn voice_moderation(tree: &ChannelTree, target: &VoiceStateRow) -> VoiceModeration {
    let Some(row) = tree.channel(target.channel_id) else {
        return VoiceModeration::default();
    };
    let controls = (row.voice.can_moderate == Some(true)).then_some(ModerationState {
        muted: target.server_muted,
        deafened: target.server_deafened,
    });
    let move_to = if row.voice.can_move == Some(true) {
        voice_channels(tree)
            .filter(|c| c.id != row.id)
            .map(|c| (c.id, Arc::clone(&c.name)))
            .collect()
    } else {
        Vec::new()
    };
    VoiceModeration { controls, move_to }
}

/// Whether `user` can be dragged out of `from` now: somebody else, on a
/// live connection, in a channel the user may move people out of. Asked at
/// the press and again at the drop.
pub fn can_drag(
    tree: &ChannelTree,
    from: ChannelId,
    user: UserId,
    me: Option<UserId>,
    live: bool,
) -> bool {
    live && me.is_some_and(|me| me != user)
        && tree
            .channel(from)
            .is_some_and(|c| c.voice.can_move == Some(true))
        && tree.voice_participants(from).iter().any(|p| p.user == user)
}

fn voice_channels(tree: &ChannelTree) -> impl Iterator<Item = &Arc<ChannelRow>> {
    tree.groups()
        .iter()
        .flat_map(|g| g.channels.iter())
        .filter(|c| c.kind == ChannelKind::Voice)
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use owncord_client::types::{Delta, DeltaKind, Rev, SessionId, VoiceRules};

    use super::*;
    use crate::VoiceParticipant;

    fn ch(n: i64) -> ChannelId {
        ChannelId::new(n).unwrap()
    }
    fn uid(n: i64) -> UserId {
        UserId::new(n).unwrap()
    }

    fn row(id: i64, kind: ChannelKind, voice: VoiceRules) -> Arc<ChannelRow> {
        Arc::new(ChannelRow {
            id: ch(id),
            name: Arc::from(format!("c{id}")),
            kind,
            category: None,
            category_id: None,
            category_position: 0,
            position: id,
            topic: None,
            can_send: None,
            can_delete_others: None,
            can_pin: None,
            can_react: None,
            can_attach: None,
            can_bypass_slow_mode: None,
            slow_mode: 0,
            text_chat: None,
            notification_default: owncord_client::types::NotificationLevel::Unset,
            voice,
            nsfw: false,
            private: false,
            nsfw_acknowledged: false,
            forum: None,
        })
    }

    fn tree(rules: VoiceRules, people: &[i64]) -> ChannelTree {
        let mut t = ChannelTree::new();
        t.apply(&Delta {
            session_id: SessionId::new(1).unwrap(),
            rev: Rev::default(),
            kind: DeltaKind::ChannelTreeChanged {
                channels: Arc::from([
                    row(1, ChannelKind::Text, VoiceRules::default()),
                    row(2, ChannelKind::Voice, rules),
                    row(3, ChannelKind::Voice, VoiceRules::default()),
                ]),
            },
        });
        let list = people
            .iter()
            .map(|u| VoiceParticipant {
                user: uid(*u),
                name: Arc::from("x"),
                speaking: false,
                silence: None,
                shield: None,
                camera: false,
                live: false,
                music: false,
                heard: false,
                doing: None,
            })
            .collect();
        t.set_voice(HashMap::from([(ch(2), list)]));
        t.set_voice_rooms(Arc::from([VoiceRoom {
            channel: ch(2),
            started_at_ms: Some(1_000),
            status: Arc::from("Quiz"),
            status_by: Some(uid(7)),
        }]));
        t
    }

    fn target() -> VoiceStateRow {
        VoiceStateRow {
            channel_id: ch(2),
            user_id: uid(7),
            muted: true,
            deafened: false,
            server_muted: true,
            server_deafened: false,
            camera: false,
            screenshare: false,
        }
    }

    #[test]
    fn the_timer_reads_like_the_current_client() {
        assert_eq!(session_timer(0, 0), "0:00");
        assert_eq!(session_timer(1_000, 66_999), "1:05");
        assert_eq!(session_timer(0, 3_600_000 + 61_000), "1:01:01");
        assert_eq!(session_timer(5_000, 1_000), "0:00", "a clock behind");
    }

    #[test]
    fn an_empty_channel_shows_nothing_of_its_last_session() {
        let rules = VoiceRules {
            max_users: 5,
            afk: true,
            ..VoiceRules::default()
        };
        let t = tree(rules, &[7]);
        let info = voice_channel_info(&t, t.channel(ch(2)).unwrap(), true, true);
        assert_eq!(
            info,
            VoiceChannelInfo {
                started_at_ms: Some(1_000),
                status: Arc::from("Quiz"),
                status_by: Some(uid(7)),
                people: Some((1, 5)),
                afk: true,
                can_set_status: true,
            }
        );
        let t = tree(rules, &[]);
        let info = voice_channel_info(&t, t.channel(ch(2)).unwrap(), false, true);
        assert_eq!((info.started_at_ms, &*info.status), (None, ""));
        assert_eq!(info.people, Some((0, 5)));
        assert!(!info.can_set_status);
    }

    #[test]
    fn the_menu_offers_what_the_server_allows_in_that_channel() {
        let rules = |can_moderate, can_move| VoiceRules {
            can_moderate,
            can_move,
            ..VoiceRules::default()
        };
        let offer = |r| voice_moderation(&tree(r, &[7]), &target());
        assert!(offer(rules(None, None)).is_empty());
        assert!(offer(rules(Some(false), Some(false))).is_empty());
        let mute_only = offer(rules(Some(true), Some(false)));
        assert_eq!(
            mute_only.controls,
            Some(ModerationState {
                muted: true,
                deafened: false
            })
        );
        assert!(mute_only.move_to.is_empty());
        let move_only = offer(rules(Some(false), Some(true)));
        assert!(move_only.controls.is_none());
        assert_eq!(move_only.move_to, [(ch(3), Arc::from("c3"))]);
    }

    /// Edge case: the person left, or the right went away, between the
    /// press and the drop.
    #[test]
    fn a_drag_ends_with_the_right_or_the_person() {
        let rules = VoiceRules {
            can_move: Some(true),
            ..VoiceRules::default()
        };
        let t = tree(rules, &[7, 1]);
        let me = Some(uid(1));
        assert!(can_drag(&t, ch(2), uid(7), me, true));
        assert!(!can_drag(&t, ch(2), uid(1), me, true), "oneself");
        assert!(!can_drag(&t, ch(2), uid(7), me, false), "offline");
        assert!(!can_drag(&tree(rules, &[1]), ch(2), uid(7), me, true));
        assert!(!can_drag(
            &tree(VoiceRules::default(), &[7]),
            ch(2),
            uid(7),
            me,
            true
        ));
    }
}
