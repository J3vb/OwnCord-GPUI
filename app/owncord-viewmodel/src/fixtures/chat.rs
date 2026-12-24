//! Sample messages, unread marks and typing.

use std::sync::Arc;

use gpui::{App, Entity};
use jiff::Timestamp;
use owncord_client::types::{
    Byline, ChannelId, DeltaGroup, DeltaKind, MessageId, MessageKey, MessageRow, Rev, RowState,
    SessionId, UnreadRow,
};

use super::{DAY_S, PEOPLE, id, user};
use crate::models::ViewModels;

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
/// from the sample's five members in turns of two. Just after midnight they
/// are closer together, so no day divider falls between them.
pub fn messages_with(channel: i64, texts: &[impl AsRef<str>]) -> Arc<[Arc<MessageRow>]> {
    let now = Timestamp::now().as_second();
    let chan = id(channel, ChannelId::new);
    let count = i64::try_from(texts.len()).unwrap_or(i64::MAX);
    let step = (now.rem_euclid(DAY_S) / count.max(1)).min(60);
    texts
        .iter()
        .enumerate()
        .map(|(i, text)| {
            let text = text.as_ref();
            let n = i64::try_from(i).unwrap_or(i64::MAX);
            let author = (n / 2) % 5 + 1;
            let at = now - step * (count - n);
            let ts = Timestamp::from_second(at).unwrap_or(Timestamp::UNIX_EPOCH);
            Arc::new(MessageRow {
                key: MessageKey::Server(id(n + 1, MessageId::new)),
                channel: chan,
                author: user(author),
                author_name: Arc::from(PEOPLE[usize::try_from(author - 1).unwrap_or(0)]),
                byline: Byline::Member,
                author_avatar: None,
                kind: None,
                content: Arc::from(text),
                rich: owncord_client::types::rich_of(text),
                timestamp: Arc::from(ts.to_string()),
                edited_at: None,
                attachments: Default::default(),
                link_cards: Default::default(),
                client_message_id: None,
                mentions: Default::default(),
                reply: None,
                reactions: Arc::default(),
                pinned: false,
                thread: None,
                group_event: None,
                call: None,
                sticker: None,
                poll: None,
                forward: None,
                state: RowState::Delivered,
            })
        })
        .collect()
}

/// Sets `channel`'s unread and mention counters in `session`.
pub fn set_unread(
    models: &Entity<ViewModels>,
    session: SessionId,
    channel: i64,
    unread: u32,
    mentions: u32,
    cx: &mut App,
) {
    let mut row = UnreadRow::default();
    row.unread = unread;
    row.mentions = mentions;
    let group = DeltaGroup::new(
        session,
        Rev(101),
        vec![DeltaKind::UnreadChanged {
            channel: id(channel, ChannelId::new),
            unread: row,
        }],
    );
    models.update(cx, |m, cx| {
        m.apply_group(group, cx);
    });
}

/// Sets who types in `channel` of `session` (`users` are user ids).
pub fn set_typing(
    models: &Entity<ViewModels>,
    session: SessionId,
    channel: i64,
    users: &[i64],
    cx: &mut App,
) {
    let group = DeltaGroup::new(
        session,
        Rev(102),
        vec![DeltaKind::TypingChanged {
            channel: id(channel, ChannelId::new),
            users: users.iter().map(|u| user(*u)).collect(),
        }],
    );
    models.update(cx, |m, cx| {
        m.apply_group(group, cx);
    });
}
