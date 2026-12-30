//! A sample session for interaction tests, screenshots and measurements
//! (feature `fixtures`): a channel tree with categories and voice channels,
//! members, voice participants and a short conversation.

use std::rc::Rc;
use std::sync::Arc;

use gpui::{App, AppContext as _, Entity};
use jiff::Timestamp;
use jiff::tz::TimeZone;
use owncord_client::types::{
    CategoryId, CategoryRow, ChannelId, ChannelKind, ChannelRow, DeltaGroup, DeltaKind, MemberRow,
    NotificationLevel, PresenceRow, Rev, RoleId, RoleRow, RosterCounts, SessionId, UserId,
    UserStatus, VoiceRoom, VoiceRules, VoiceStateRow, WindowKey,
};

use crate::models::ViewModels;

mod call;
mod chat;
mod direct;
mod here;
mod load;
mod people;
mod search;

use call::voice_state;

pub use call::{
    call, call_in, call_with_camera, identities, lounge, measure, music, not_decrypted, set_calls,
    set_ring, set_voice, waits_for,
};
pub use chat::{messages, messages_with, set_typing, set_unread};
pub use direct::{dm, group, group_row, request, set_dms, set_inbox, set_requests};
pub use here::{here, shows};
pub use load::load;
pub use people::{crowd, set_blocks};
pub use search::{search_hit, search_page};

/// The sample's voice channel with people in it.
pub const LOUNGE: i64 = 10;

/// The sample's first text channel.
pub const GENERAL: i64 = 1;

const PEOPLE: [&str; 5] = ["owl", "fox", "heron", "lynx", "otter"];

#[expect(clippy::expect_used, reason = "constant, valid ids")]
fn id<T>(n: i64, f: impl Fn(i64) -> Option<T>) -> T {
    f(n).expect("positive id")
}

fn user(n: i64) -> UserId {
    id(n, UserId::new)
}

fn channel(
    n: i64,
    name: &str,
    kind: ChannelKind,
    cat: (i64, &str, i64),
    topic: Option<&str>,
) -> Arc<ChannelRow> {
    Arc::new(ChannelRow {
        id: id(n, ChannelId::new),
        name: Arc::from(name),
        kind,
        category_id: Some(id(cat.0, CategoryId::new)),
        category: Some(Arc::from(cat.1)),
        category_position: cat.2,
        position: n,
        topic: topic.map(Arc::from),
        can_send: None,
        can_attach: None,
        can_bypass_slow_mode: None,
        slow_mode: 0,
        text_chat: None,
        can_delete_others: None,
        can_pin: None,
        can_react: None,
        voice: owncord_client::types::VoiceRules::default(),
        nsfw: false,
        private: false,
        nsfw_acknowledged: false,
        notification_default: NotificationLevel::Unset,
        forum: None,
    })
}

/// The sample channel tree.
pub fn channels() -> Arc<[Arc<ChannelRow>]> {
    let text = (1, "Text Channels", 0);
    let voice = (2, "Voice Channels", 1);
    Arc::from(vec![
        channel(
            GENERAL,
            "general",
            ChannelKind::Text,
            text,
            Some("Anything goes"),
        ),
        channel(2, "games", ChannelKind::Text, text, None),
        channel(3, "music", ChannelKind::Text, text, None),
        channel(4, "photos", ChannelKind::Text, text, None),
        channel(10, "Lounge", ChannelKind::Voice, voice, None),
        channel(11, "Game room", ChannelKind::Voice, voice, None),
    ])
}

const DAY_S: i64 = 86_400;

/// The `ready` of the sample session: tree, members and `general`'s
/// window with `count` messages.
pub fn ready(session: SessionId, count: usize) -> DeltaGroup {
    let mut kinds = vec![DeltaKind::ChannelTreeChanged {
        channels: channels(),
    }];
    kinds.push(DeltaKind::MembersSnapshot {
        members: PEOPLE
            .iter()
            .enumerate()
            .map(|(i, name)| {
                (
                    Arc::new(MemberRow::new(
                        user(i64::try_from(i).unwrap_or(0) + 1),
                        name,
                    )),
                    Arc::new(PresenceRow::new(UserStatus::Online)),
                )
            })
            .collect::<Vec<_>>()
            .into(),
    });
    kinds.push(DeltaKind::VoiceRosterChanged {
        roster: (1..=3).map(|n| voice_state(LOUNGE, n)).collect(),
        counts: RosterCounts::default(),
    });
    kinds.push(DeltaKind::WindowSnapshot {
        window: WindowKey(id(GENERAL, ChannelId::new)),
        rev: Rev(1),
        rows: messages(GENERAL, count),
        stale: false,
    });
    DeltaGroup::new(session, Rev(1), kinds)
}

fn person_name(n: i64) -> String {
    usize::try_from(n - 1)
        .ok()
        .and_then(|i| PEOPLE.get(i))
        .map_or_else(|| format!("user{n}"), |p| (*p).to_owned())
}

/// Lets the user manage the channels, and makes the sample's categories the
/// server's.
pub fn manage_channels(models: &Entity<ViewModels>, session: SessionId, cx: &mut App) {
    let mut role = RoleRow::new(id(7, RoleId::new), "Helper", 7);
    role.permissions = crate::Right::MANAGE_CHANNELS.bits();
    let mut categories: Vec<Arc<CategoryRow>> = Vec::new();
    for c in channels().iter() {
        let (Some(own), Some(name)) = (c.category_id, &c.category) else {
            continue;
        };
        if categories.iter().all(|had| had.id != own) {
            categories.push(Arc::new(CategoryRow {
                id: own,
                name: Arc::clone(name),
                position: c.category_position,
            }));
        }
    }
    models.update(cx, |m, cx| {
        let Some(me) = m.servers.read(cx).user(session) else {
            return;
        };
        let mut member = MemberRow::new(me, "owl");
        member.role_ids = [role.id].into();
        let rows = vec![
            DeltaKind::RolesChanged {
                roles: [Arc::new(role)].into(),
            },
            DeltaKind::MemberChanged {
                row: Arc::new(member),
            },
            DeltaKind::CategoriesChanged {
                categories: categories.into(),
            },
        ];
        m.apply_group(DeltaGroup::new(session, Rev(90), rows), cx);
    });
}

/// The sample's voice channels as a busy evening: Lounge (five at most, a
/// status set by fox, open for `seconds`) with three people, Game room (eight
/// at most) with one, and an AFK channel. The user may move people.
pub fn set_rooms(models: &Entity<ViewModels>, session: SessionId, seconds: i64, cx: &mut App) {
    let rules = |max_users, afk| VoiceRules {
        can_moderate: Some(true),
        can_move: Some(true),
        max_users,
        afk,
        ..VoiceRules::default()
    };
    let mut tree: Vec<Arc<ChannelRow>> = channels().to_vec();
    let voice = (2, "Voice Channels", 1);
    tree.push(channel(12, "AFK", ChannelKind::Voice, voice, None));
    for row in &mut tree {
        let row = Arc::make_mut(row);
        match row.id.get() {
            LOUNGE => row.voice = rules(5, false),
            11 => row.voice = rules(8, false),
            12 => row.voice = rules(0, true),
            _ => {}
        }
    }
    let now = Timestamp::now().as_millisecond();
    let room = |n, ago: i64, status: &str, by| VoiceRoom {
        channel: id(n, ChannelId::new),
        started_at_ms: Some(now - ago * 1000),
        status: Arc::from(status),
        status_by: Some(user(by)),
    };
    let kinds = vec![
        DeltaKind::ChannelTreeChanged {
            channels: tree.into(),
        },
        DeltaKind::VoiceRosterChanged {
            roster: Arc::from([
                VoiceStateRow {
                    screenshare: true,
                    ..voice_state(LOUNGE, 2)
                },
                voice_state(LOUNGE, 3),
                voice_state(LOUNGE, 1),
                voice_state(11, 5),
            ]),
            counts: RosterCounts::default(),
        },
        DeltaKind::VoiceRoomsChanged {
            rooms: Arc::from([
                room(LOUNGE, seconds, "Helldivers, join!", 2),
                room(11, seconds + 2967, "Finishing the raid", 5),
            ]),
        },
    ];
    let group = DeltaGroup::new(session, Rev(103), kinds);
    models.update(cx, |m, cx| m.apply_group(group, cx));
}

/// Empty view models in UTC, for a test or a measurement that fills them.
pub fn models(cx: &mut App) -> Entity<ViewModels> {
    cx.new(|cx| ViewModels::new(cx, TimeZone::UTC, Rc::new(|_| {})))
}
