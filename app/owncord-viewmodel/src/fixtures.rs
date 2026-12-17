//! A sample session for interaction tests, screenshots and measurements
//! (feature `fixtures`): a channel tree with categories and voice channels,
//! members, voice participants and a short conversation.

use std::sync::Arc;

use gpui::{App, Entity};
use jiff::Timestamp;
use owncord_client::types::{
    AttemptId, Byline, CategoryId, ChannelId, ChannelKind, ChannelRow, ConnectionState, DeltaGroup,
    DeltaKind, MemberRow, MessageId, MessageKey, MessageRow, PresenceRow, Rev, RowState, SessionId,
    UserId, UserStatus, WindowKey,
};

use crate::channel_tree::VoiceParticipant;
use crate::router::ViewModels;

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
        nsfw: false,
        private: false,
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

/// `count` messages in `channel`, one a minute up to now, cycling through
/// a short conversation.
pub fn messages(channel: i64, count: usize) -> Arc<[Arc<MessageRow>]> {
    let lines = [
        "Anyone up for a game night later?",
        "Yes, give me twenty minutes.",
        "Same here, I will bring the playlist.",
        "Count me in.",
        "Took a photo on the hike this morning.",
        "That looks great.",
        "Lounge in five, then?",
        "On my way.",
    ];
    let texts: Vec<&str> = (0..count).map(|i| lines[i % lines.len()]).collect();
    messages_with(channel, &texts)
}

/// One message per text in `channel`, oldest first, one a minute up to now,
/// from the sample's five members in turns of two.
pub fn messages_with(channel: i64, texts: &[impl AsRef<str>]) -> Arc<[Arc<MessageRow>]> {
    let now = Timestamp::now().as_second();
    let chan = id(channel, ChannelId::new);
    let count = i64::try_from(texts.len()).unwrap_or(i64::MAX);
    texts
        .iter()
        .enumerate()
        .map(|(i, text)| {
            let text = text.as_ref();
            let n = i64::try_from(i).unwrap_or(i64::MAX);
            let author = (n / 2) % 5 + 1;
            let at = now - 60 * (count - n);
            let ts = Timestamp::from_second(at).unwrap_or(Timestamp::UNIX_EPOCH);
            Arc::new(MessageRow {
                key: MessageKey::Server(id(n + 1, MessageId::new)),
                channel: chan,
                author: user(author),
                author_name: Arc::from(PEOPLE[usize::try_from(author - 1).unwrap_or(0)]),
                byline: Byline::Member,
                kind: None,
                content: Arc::from(text),
                rich: owncord_client::types::rich_of(text),
                timestamp: Arc::from(ts.to_string()),
                edited_at: None,
                attachments: 0,
                client_message_id: None,
                mentions: Default::default(),
                state: RowState::Delivered,
            })
        })
        .collect()
}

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
    kinds.push(DeltaKind::WindowSnapshot {
        window: WindowKey(id(GENERAL, ChannelId::new)),
        rev: Rev(1),
        rows: messages(GENERAL, count),
        stale: false,
    });
    DeltaGroup::new(session, Rev(1), kinds)
}

/// Applies the sample to `models`, signed in as `owl` on
/// `chat.example:8443`, with three people in Lounge (one speaking).
pub fn load(models: &Entity<ViewModels>, session: SessionId, count: usize, cx: &mut App) {
    models.update(cx, |m, cx| {
        m.servers.update(cx, |s, _| {
            s.signed_in("chat.example:8443", "chat.example:8443", session);
            s.set_user_name(session, "owl");
            s.set_state(
                session,
                &ConnectionState::Connected {
                    attempt: AttemptId(1),
                },
            );
        });
        m.navigator.update(cx, |n, _| {
            n.open_server(session);
        });
        m.apply_group(ready(session, count), cx);
        m.tree.update(cx, |t, cx| {
            let people = (1..=3)
                .map(|n| VoiceParticipant {
                    user: user(n),
                    name: Arc::from(PEOPLE[usize::try_from(n - 1).unwrap_or(0)]),
                    speaking: n == 1,
                })
                .collect();
            t.set_voice_participants(id(10, ChannelId::new), people);
            cx.notify();
        });
        m.servers.update(cx, |_, cx| cx.notify());
        m.navigator.update(cx, |_, cx| cx.notify());
    });
}
