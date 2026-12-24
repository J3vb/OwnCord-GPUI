//! Sample direct messages, groups and message requests.

use std::sync::Arc;

use gpui::{App, Entity};
use jiff::Timestamp;
use owncord_client::types::{
    Byline, ChannelId, ChatMessageKind, DeltaGroup, DeltaKind, DmPeer, DmRequestId, DmRow,
    GroupEvent, InboxState, MessageId, MessageKey, MessageKind, MessageRow, RequestPreview,
    RequestRow, RequestSender, Rev, RowState, SessionId, UserStatus,
};

use super::{DAY_S, id, person_name, user};
use crate::models::ViewModels;

/// A 1:1 DM, channel `channel`, with the sample person `peer_name` (user
/// `peer_id`) and `preview` as its last line (sent a minute ago).
pub fn dm(channel: i64, peer_name: &str, peer_id: i64, preview: &str) -> Arc<DmRow> {
    let at = Timestamp::now()
        .checked_sub(jiff::SignedDuration::from_secs(60))
        .unwrap_or_else(|_| Timestamp::now());
    Arc::new(DmRow {
        id: id(channel, ChannelId::new),
        name: Arc::from(""),
        is_group: false,
        peers: vec![DmPeer {
            id: user(peer_id),
            username: Arc::from(peer_name),
            display_name: Arc::from(""),
            avatar: Arc::from(""),
            status: UserStatus::Online,
        }]
        .into(),
        owner: None,
        icon: Arc::from(""),
        last_message: None,
        last_author: None,
        preview: owncord_client::types::rich_of(preview),
        last_at: Arc::from(at.to_string()),
    })
}

/// A group DM, channel `channel`, named `name` ("" for none), owned by
/// `owner`, with the sample people `peers` besides the viewer (owl, user 1).
pub fn group(
    channel: i64,
    name: &str,
    owner: Option<i64>,
    peers: &[i64],
    preview: &str,
) -> Arc<DmRow> {
    let at = Timestamp::now()
        .checked_sub(jiff::SignedDuration::from_secs(60))
        .unwrap_or_else(|_| Timestamp::now());
    Arc::new(DmRow {
        id: id(channel, ChannelId::new),
        name: Arc::from(name),
        is_group: true,
        peers: peers
            .iter()
            .map(|p| DmPeer {
                id: user(*p),
                username: Arc::from(person_name(*p)),
                display_name: Arc::from(""),
                avatar: Arc::from(""),
                status: UserStatus::Online,
            })
            .collect(),
        owner: owner.map(user),
        icon: Arc::from(""),
        last_message: None,
        last_author: None,
        preview: owncord_client::types::rich_of(preview),
        last_at: Arc::from(at.to_string()),
    })
}

/// A group DM's server-written row of `kind` by sample person `author`,
/// `event` as its `group_event` block, message id `message`, a minute ago.
pub fn group_row(
    channel: i64,
    message: i64,
    author: i64,
    kind: ChatMessageKind,
    event: GroupEvent,
) -> Arc<MessageRow> {
    let now = Timestamp::now().as_second();
    let at = Timestamp::from_second(now - now.rem_euclid(DAY_S).min(60))
        .unwrap_or(Timestamp::UNIX_EPOCH);
    // The server's English fallback sentence, which the views never use.
    let content = "fallback sentence from the server";
    Arc::new(MessageRow {
        key: MessageKey::Server(id(message, MessageId::new)),
        channel: id(channel, ChannelId::new),
        author: user(author),
        author_name: Arc::from(person_name(author)),
        byline: Byline::Member,
        author_avatar: None,
        kind: Some(MessageKind::Known(kind)),
        content: Arc::from(content),
        rich: owncord_client::types::rich_of(content),
        timestamp: Arc::from(at.to_string()),
        edited_at: None,
        attachments: Default::default(),
        link_cards: Default::default(),
        client_message_id: None,
        mentions: Default::default(),
        reply: None,
        reactions: Arc::default(),
        pinned: false,
        thread: None,
        group_event: Some(event),
        call: None,
        sticker: None,
        poll: None,
        forward: None,
        state: RowState::Delivered,
    })
}

/// Replaces `session`'s open DMs (most recent first) as core does.
pub fn set_dms(
    models: &Entity<ViewModels>,
    session: SessionId,
    dms: Vec<Arc<DmRow>>,
    cx: &mut App,
) {
    let group = DeltaGroup::new(
        session,
        Rev(100),
        vec![DeltaKind::DmsChanged { dms: dms.into() }],
    );
    models.update(cx, |m, cx| {
        m.apply_group(group, cx);
    });
}

/// A waiting message request `request` from `sender` (user `sender_id`,
/// no nickname) whose held DM is channel `channel`; `text` is the held
/// message, `None` for a request with no text.
pub fn request(
    request: i64,
    channel: i64,
    sender_id: i64,
    sender: &str,
    text: Option<&str>,
) -> Arc<RequestRow> {
    let at = Timestamp::now()
        .checked_sub(jiff::SignedDuration::from_secs(120))
        .unwrap_or_else(|_| Timestamp::now())
        .to_string();
    Arc::new(RequestRow {
        id: id(request, DmRequestId::new),
        channel: id(channel, ChannelId::new),
        sender: RequestSender {
            id: user(sender_id),
            username: Arc::from(sender),
            display_name: Arc::from(""),
        },
        preview: text.map(|t| RequestPreview {
            message: None,
            content: owncord_client::types::rich_of(t),
            at: Arc::from(at.as_str()),
        }),
        created_at: Arc::from(at.as_str()),
    })
}

/// Replaces `session`'s waiting message requests (newest first) as core
/// does.
pub fn set_requests(
    models: &Entity<ViewModels>,
    session: SessionId,
    requests: Vec<Arc<RequestRow>>,
    cx: &mut App,
) {
    let group = DeltaGroup::new(
        session,
        Rev(101),
        vec![DeltaKind::DmRequestsChanged {
            requests: requests.into(),
        }],
    );
    models.update(cx, |m, cx| {
        m.apply_group(group, cx);
    });
}

pub(super) fn inbox(session: SessionId, state: InboxState) -> DeltaGroup {
    DeltaGroup::new(session, Rev(101), vec![DeltaKind::DmInboxChanged { state }])
}

/// Says where `session`'s message request list stands, as core does.
pub fn set_inbox(models: &Entity<ViewModels>, session: SessionId, state: InboxState, cx: &mut App) {
    models.update(cx, |m, cx| {
        m.apply_group(inbox(session, state), cx);
    });
}
