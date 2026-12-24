//! Who is in which voice channel of one session, as the channel tree lists
//! them (UI-14).

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use owncord_client::types::{ChannelId, RosterCounts, SessionId, UserId, VoiceStateRow};

use crate::call::chimes::Others;
use crate::channels::tree::{ModeratorAct, Silence, VoiceParticipant};

/// Who is in which voice channel of one session, in the order they
/// arrived, as the channel tree lists them (the current client keeps a
/// channel's participants in arrival order).
#[derive(Debug, Default)]
pub struct VoiceRoster {
    session: Option<SessionId>,
    rows: Arc<[VoiceStateRow]>,
    /// Per user: the channel they were last seen in and when they arrived
    /// there (a counter).
    arrived: HashMap<UserId, (ChannelId, u64)>,
    next: u64,
    counts: RosterCounts,
}

impl VoiceRoster {
    /// Nobody in voice.
    pub fn new() -> Self {
        Self::default()
    }

    /// The session the roster belongs to.
    pub fn session(&self) -> Option<SessionId> {
        self.session
    }

    /// Everyone in voice, by user id.
    pub fn rows(&self) -> &[VoiceStateRow] {
        &self.rows
    }

    /// Who is in `channel`, in the order they arrived.
    pub fn in_channel(&self, channel: ChannelId) -> Vec<UserId> {
        self.rows_in(channel).iter().map(|r| r.user_id).collect()
    }

    /// Everybody in `channel` who shares a screen.
    pub fn sharing(&self, channel: ChannelId) -> BTreeSet<UserId> {
        let rows = (self.rows.iter()).filter(|r| r.channel_id == channel && r.screenshare);
        rows.map(|r| r.user_id).collect()
    }

    /// The server's row of `user`.
    pub fn row(&self, user: UserId) -> Option<&VoiceStateRow> {
        self.rows.iter().find(|r| r.user_id == user)
    }

    /// Takes the whole roster of `session`. A user new to a channel (a
    /// join, or a move from another) goes after those already in it; users
    /// that arrive together go by id.
    pub fn set(&mut self, session: SessionId, rows: Arc<[VoiceStateRow]>) {
        if self.session != Some(session) {
            *self = Self {
                session: Some(session),
                ..Self::default()
            };
        }
        self.arrived
            .retain(|u, (c, _)| rows.iter().any(|r| r.user_id == *u && r.channel_id == *c));
        let mut new: Vec<&VoiceStateRow> = rows
            .iter()
            .filter(|r| !self.arrived.contains_key(&r.user_id))
            .collect();
        new.sort_by_key(|r| r.user_id);
        for r in new {
            self.next += 1;
            self.arrived.insert(r.user_id, (r.channel_id, self.next));
        }
        self.rows = rows;
    }

    /// Notes what the roster went through.
    pub fn set_counts(&mut self, counts: RosterCounts) {
        self.counts = counts;
    }

    /// Everyone but `me` in `channel`.
    pub fn others(&self, channel: ChannelId, me: Option<UserId>) -> Others {
        let users = self
            .rows
            .iter()
            .filter(|r| r.channel_id == channel && Some(r.user_id) != me)
            .map(|r| r.user_id)
            .collect();
        Others {
            users: Arc::new(users),
            joins: self.counts.joins_in(channel),
            resyncs: self.counts.resyncs,
        }
    }

    /// Forgets `session`'s roster.
    pub fn session_ended(&mut self, session: SessionId) {
        if self.session == Some(session) {
            *self = Self::default();
        }
    }

    /// The rows of everybody in `channel`, in the order they arrived.
    pub fn rows_in(&self, channel: ChannelId) -> Vec<&VoiceStateRow> {
        let mut rows: Vec<&VoiceStateRow> = (self.rows.iter())
            .filter(|r| r.channel_id == channel)
            .collect();
        rows.sort_by_key(|r| self.arrived.get(&r.user_id).map_or(u64::MAX, |a| a.1));
        rows
    }

    /// The participants of each voice channel: their names from `name`
    /// (empty when the member is not known yet), the ring lit for everyone
    /// in `speaking`.
    pub fn participants(
        &self,
        name: impl Fn(UserId) -> Option<Arc<str>>,
        speaking: &[UserId],
    ) -> HashMap<ChannelId, Vec<VoiceParticipant>> {
        let mut rows: Vec<&VoiceStateRow> = self.rows.iter().collect();
        rows.sort_by_key(|r| self.arrived.get(&r.user_id).map_or(u64::MAX, |a| a.1));
        let mut out: HashMap<ChannelId, Vec<VoiceParticipant>> = HashMap::new();
        for r in rows {
            out.entry(r.channel_id).or_default().push(VoiceParticipant {
                user: r.user_id,
                name: name(r.user_id).unwrap_or_else(|| Arc::from("")),
                speaking: speaking.contains(&r.user_id),
                camera: r.camera,
                live: r.screenshare,
                music: false,
                heard: false,
                doing: None,
                silence: silence(r),
                shield: None,
            });
        }
        out
    }
}

/// The icon of `row`, with the rules of the current client's
/// `voiceRowModel.ts` (`audioModel`).
fn silence(row: &VoiceStateRow) -> Option<Silence> {
    let deafened = row.deafened || row.server_deafened;
    let by_moderator = if row.server_deafened {
        Some(ModeratorAct::Deafened)
    } else if row.server_muted {
        Some(ModeratorAct::Muted)
    } else {
        None
    };
    (deafened || row.muted || row.server_muted).then_some(Silence {
        deafened,
        by_moderator,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn ch(n: i64) -> ChannelId {
        ChannelId::new(n).unwrap()
    }

    fn uid(n: i64) -> UserId {
        UserId::new(n).unwrap()
    }

    fn sid() -> SessionId {
        SessionId::new(1).unwrap()
    }

    fn row(user: i64, channel: i64) -> VoiceStateRow {
        VoiceStateRow {
            channel_id: ch(channel),
            user_id: uid(user),
            muted: false,
            deafened: false,
            server_muted: false,
            server_deafened: false,
            camera: false,
            screenshare: false,
        }
    }

    fn listed(r: &VoiceRoster, channel: i64, speaking: &[UserId]) -> Vec<(i64, bool)> {
        let names = |u: UserId| (u.get() != 9).then(|| Arc::from(format!("u{}", u.get())));
        r.participants(names, speaking)
            .remove(&ch(channel))
            .unwrap_or_default()
            .into_iter()
            .map(|p| (p.user.get(), p.speaking))
            .collect()
    }

    #[test]
    fn participants_keep_their_arrival_order_and_show_who_speaks() {
        let mut r = VoiceRoster::new();
        r.set(sid(), Arc::from(vec![row(5, 10), row(2, 10)]));
        assert_eq!(
            listed(&r, 10, &[]),
            [(2, false), (5, false)],
            "together: by id"
        );
        r.set(sid(), Arc::from(vec![row(1, 10), row(2, 10), row(5, 10)]));
        assert_eq!(listed(&r, 10, &[]), [(2, false), (5, false), (1, false)]);
        // 2 moves to 11 and back: last in 10 now.
        r.set(sid(), Arc::from(vec![row(1, 10), row(2, 11), row(5, 10)]));
        assert_eq!(listed(&r, 11, &[]), [(2, false)]);
        r.set(sid(), Arc::from(vec![row(1, 10), row(2, 10), row(5, 10)]));
        assert_eq!(listed(&r, 10, &[]), [(5, false), (1, false), (2, false)]);
        // The rings: everyone who speaks.
        assert_eq!(
            listed(&r, 10, &[uid(1), uid(2)]),
            [(5, false), (1, true), (2, true)]
        );
        // An unknown member is listed with no name, the view names them.
        r.set(sid(), Arc::from(vec![row(9, 10)]));
        let p = r.participants(|_| None, &[]);
        assert_eq!(p[&ch(10)][0].name.as_ref(), "");
        // Another session starts over.
        let other = SessionId::new(2).unwrap();
        r.set(other, Arc::from(vec![row(3, 10)]));
        assert_eq!(r.session(), Some(other));
        r.session_ended(other);
        assert!(r.rows().is_empty());
    }

    /// One icon per participant: a deafen wins over a mute, and what a
    /// moderator did wins over what the user did.
    #[test]
    fn a_participant_shows_one_mute_or_deafen_icon() {
        let shown = |muted, deafened, server_muted, server_deafened| {
            silence(&VoiceStateRow {
                muted,
                deafened,
                server_muted,
                server_deafened,
                ..row(1, 10)
            })
            .map(|s| (s.deafened, s.by_moderator))
        };
        assert_eq!(shown(false, false, false, false), None);
        assert_eq!(shown(true, false, false, false), Some((false, None)));
        assert_eq!(shown(true, true, false, false), Some((true, None)));
        assert_eq!(
            shown(true, false, true, false),
            Some((false, Some(ModeratorAct::Muted)))
        );
        assert_eq!(
            shown(true, true, true, false),
            Some((true, Some(ModeratorAct::Muted)))
        );
        assert_eq!(
            shown(true, true, true, true),
            Some((true, Some(ModeratorAct::Deafened)))
        );
    }
}
