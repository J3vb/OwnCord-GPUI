//! A sample session for interaction tests, screenshots and measurements
//! (feature `fixtures`): a channel tree with categories and voice channels,
//! members, voice participants and a short conversation.

use std::sync::Arc;

use gpui::{App, Entity};
use jiff::Timestamp;
use owncord_client::types::{
    AttemptId, Byline, CallMedia, CallStatus, CallsView, CameraState, CategoryId, CategoryRow,
    ChannelId, ChannelKind, ChannelRow, ChatMessageKind, ConnectionState, DeltaGroup, DeltaKind,
    DmPeer, DmRequestId, DmRow, EngineState, GroupEvent, InboxState, IncomingCall, JoinAttempt,
    MemberRow, MessageId, MessageKey, MessageKind, MessageRow, NotificationLevel, PeerSecurity,
    PeerTrust, PresenceRow, RequestId, RequestPreview, RequestRow, RequestSender, Rev, RoleId,
    RoleRow, RosterCounts, RowState, SearchHit, SearchPage, SearchUser, SessionId, SharedSound,
    SoundShareState, SoundSource, Timestamp as WireTimestamp, Traffic, UnreadRow, UserId,
    UserStatus, VoiceOwner, VoiceQuality, VoiceRoom, VoiceRules, VoiceStateRow, VoiceWatching,
    WindowKey,
};

use crate::router::ViewModels;

mod here;

pub use here::{here, shows};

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

const DAY_S: i64 = 86_400;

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

/// A search hit: message `message` of channel `channel` (named `channel_name`)
/// by sample member `author` (1 to 5), sent 2026-03-14 10:30 UTC.
pub fn search_hit(
    message: i64,
    channel: i64,
    channel_name: &str,
    author: i64,
    content: &str,
) -> SearchHit {
    SearchHit {
        message_id: id(message, MessageId::new),
        channel_id: id(channel, ChannelId::new),
        channel_name: channel_name.to_owned(),
        user: SearchUser {
            id: user(author),
            username: PEOPLE[usize::try_from(author - 1).unwrap_or(0) % PEOPLE.len()].to_owned(),
            avatar: None,
        },
        content: content.to_owned(),
        timestamp: WireTimestamp("2026-03-14T10:30:00Z".to_owned()),
        mentions: Vec::new(),
        mentions_everyone: false,
        thread_parent_id: None,
        sticker: None,
        webhook_author: None,
        imported_author: None,
    }
}

/// A search reply of `hits` with the `next_before` cursor.
pub fn search_page(hits: Vec<SearchHit>, next_before: Option<i64>) -> SearchPage {
    SearchPage {
        results: hits,
        next_before: next_before.map(|n| id(n, MessageId::new)),
    }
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

/// Applies the sample to `models`, signed in as `owl` (user 1) on
/// `chat.example:8443`, with three people in Lounge, and shows it.
pub fn load(models: &Entity<ViewModels>, session: SessionId, count: usize, cx: &mut App) {
    shows(session);
    models.update(cx, |m, cx| {
        m.servers.update(cx, |s, _| {
            s.signed_in("chat.example:8443", "chat.example:8443", session);
            s.set_user_name(session, "owl");
            s.set_user(session, user(1));
            s.set_state(
                session,
                &ConnectionState::Connected {
                    attempt: AttemptId(1),
                    restart_at: None,
                },
            );
        });
        m.navigator.update(cx, |n, _| {
            n.open_server(session);
        });
        m.apply_group(ready(session, count), cx);
        m.apply_group(inbox(session, InboxState::Ready), cx);
        m.servers.update(cx, |_, cx| cx.notify());
        m.navigator.update(cx, |_, cx| cx.notify());
    });
}

/// The first `people` sample people are in Lounge; `cameras` have their
/// camera on and `screens` share a screen (the sample user's own come from
/// the call, [`call_with_camera`]).
pub fn lounge(
    models: &Entity<ViewModels>,
    session: SessionId,
    people: i64,
    cameras: &[i64],
    screens: &[i64],
    cx: &mut App,
) {
    let roster = (1..=people)
        .map(|n| VoiceStateRow {
            channel_id: id(LOUNGE, ChannelId::new),
            user_id: user(n),
            muted: n == 3,
            deafened: false,
            server_muted: false,
            server_deafened: false,
            camera: cameras.contains(&n),
            screenshare: screens.contains(&n),
        })
        .collect();
    let group = DeltaGroup::new(
        session,
        Rev(50),
        vec![DeltaKind::VoiceRosterChanged {
            roster,
            counts: RosterCounts::default(),
        }],
    );
    models.update(cx, |m, cx| {
        m.apply_group(group, cx);
    });
}

/// The sample user's call in Lounge on `session`, as the client reports it
/// once connected and secured, speaking; `elapsed` ago.
pub fn call(
    models: &Entity<ViewModels>,
    session: SessionId,
    elapsed: std::time::Duration,
    cx: &mut App,
) {
    call_with_camera(models, session, elapsed, CameraState::Off, cx);
}

/// [`call`] with the sample user's own camera as given.
pub fn call_with_camera(
    models: &Entity<ViewModels>,
    session: SessionId,
    elapsed: std::time::Duration,
    camera: CameraState,
    cx: &mut App,
) {
    held(models, session, LOUNGE, elapsed, camera, cx);
}

/// The call of [`call`] measured these pings, one every two seconds, and
/// what a voice call carries.
pub fn measure(models: &Entity<ViewModels>, pings: &[u32], cx: &mut App) {
    let CallStatus::Held {
        owner,
        mut media,
        moved,
    } = models.read(cx).voice.read(cx).status().clone()
    else {
        return;
    };
    for ms in pings {
        media.sound = Some((128_000, VoiceQuality::High));
        media.measured += 1;
        media.rtt_ms = Some(*ms);
        let traffic = |bytes_per_sec, packets, total_bytes| Traffic {
            bytes_per_sec,
            packets,
            total_bytes,
        };
        media.sent = traffic(8_120, 6_204, 6_010_000);
        media.received = traffic(15_600, 12_110, 11_400_000);
        let status = CallStatus::Held {
            owner,
            media: media.clone(),
            moved,
        };
        models.update(cx, |m, cx| {
            m.set_call_status(status, std::time::Instant::now(), cx);
        });
    }
}

/// The music of the held call: whether the user shares some, who else does,
/// and what the others watch and hear.
pub fn music(
    models: &Entity<ViewModels>,
    own: SoundShareState,
    sharers: &[i64],
    others: &[VoiceWatching],
    cx: &mut App,
) {
    let mut status = models.read(cx).voice.read(cx).status().clone();
    let CallStatus::Held { media, .. } = &mut status else {
        return;
    };
    media.music = own;
    let sound = |n: &i64| SoundSource {
        user: user(*n),
        sound: SharedSound::Music,
    };
    media.shared_sounds = sharers.iter().map(sound).collect();
    media.watching = others.into();
    models.update(cx, |m, cx| {
        m.set_call_status(status, std::time::Instant::now(), cx);
    });
}

/// What the call knows about the others' keys: who, how far they are
/// trusted, and the safety number, which stands for the key too. The user
/// has the number `OWN1 OWN2`.
pub fn identities(
    models: &Entity<ViewModels>,
    peers: &[(i64, PeerTrust, Option<&str>)],
    cx: &mut App,
) {
    let mut status = models.read(cx).voice.read(cx).status().clone();
    let CallStatus::Held { media, .. } = &mut status else {
        return;
    };
    media.own_safety = Some(Arc::from("OWN1 OWN2"));
    let peers = peers.iter().map(|(who, trust, number)| {
        let peer = PeerSecurity {
            user: user(*who),
            trust: *trust,
            safety_number: number.map(Arc::from),
            key: number.map(Arc::from),
        };
        (peer.user, peer)
    });
    media.peers = Arc::new(peers.collect());
    models.update(cx, |m, cx| {
        m.set_call_status(status, std::time::Instant::now(), cx);
    });
}

/// [`call`] in `channel`.
pub fn call_in(
    models: &Entity<ViewModels>,
    session: SessionId,
    channel: i64,
    elapsed: std::time::Duration,
    cx: &mut App,
) {
    held(models, session, channel, elapsed, CameraState::Off, cx);
}

/// The sample user's call in `channel`.
fn held(
    models: &Entity<ViewModels>,
    session: SessionId,
    channel: i64,
    elapsed: std::time::Duration,
    camera: CameraState,
    cx: &mut App,
) {
    let owner = VoiceOwner {
        session_id: session,
        channel: id(channel, ChannelId::new),
        join_attempt: JoinAttempt(1),
        request_id: RequestId::from_random_bytes([1; 16]),
    };
    let media = CallMedia {
        state: Some(EngineState::Connected { secured: true }),
        was_connected: true,
        speaking: Arc::from([user(1)]),
        own_speaking: true,
        camera,
        ..CallMedia::default()
    };
    let started = std::time::Instant::now()
        .checked_sub(elapsed)
        .unwrap_or_else(std::time::Instant::now);
    models.update(cx, |m, cx| {
        m.set_call_status(
            CallStatus::Joining {
                session,
                channel: owner.channel,
                moved: false,
                resumes: Default::default(),
            },
            started,
            cx,
        );
        m.set_call_status(
            CallStatus::Held {
                owner,
                media,
                moved: false,
            },
            started,
            cx,
        );
    });
}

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

/// A large server over the sample: `members` people under two hoisted
/// roles, two in three of them present and every fourth with a custom
/// status, and `channels` more text channels.
pub fn crowd(
    models: &Entity<ViewModels>,
    session: SessionId,
    members: i64,
    extra_channels: i64,
    cx: &mut App,
) {
    let role = |n: i64, name: &str| {
        let mut r = RoleRow::new(id(n, RoleId::new), name, n);
        r.hoist = true;
        r.color = Some(Arc::from("#5865f2"));
        Arc::new(r)
    };
    let people: Vec<_> = (1..=members)
        .map(|n| {
            let mut row = MemberRow::new(user(n), &person_name(n));
            if n % 50 == 1 {
                row.role_ids = Arc::from([id(2, RoleId::new)]);
            } else if n % 10 == 1 {
                row.role_ids = Arc::from([id(1, RoleId::new)]);
            }
            let status = match n % 3 {
                0 => UserStatus::Offline,
                1 => UserStatus::Online,
                _ => UserStatus::Idle,
            };
            let mut presence = PresenceRow::new(status);
            if n % 4 == 0 {
                presence.custom_status = Some(Arc::from("away for a bit"));
            }
            (Arc::new(row), Arc::new(presence))
        })
        .collect();
    let mut tree = channels().to_vec();
    tree.extend((0..extra_channels).map(|n| {
        channel(
            1000 + n,
            &format!("room-{n}"),
            ChannelKind::Text,
            (1, "Text Channels", 0),
            None,
        )
    }));
    let group = DeltaGroup::new(
        session,
        Rev(60),
        vec![
            DeltaKind::ChannelTreeChanged {
                channels: tree.into(),
            },
            DeltaKind::RolesChanged {
                roles: Arc::from([role(2, "Owner"), role(1, "Moderator")]),
            },
            DeltaKind::MembersSnapshot {
                members: people.into(),
            },
        ],
    );
    models.update(cx, |m, cx| m.apply_group(group, cx));
}

fn person_name(n: i64) -> String {
    usize::try_from(n - 1)
        .ok()
        .and_then(|i| PEOPLE.get(i))
        .map_or_else(|| format!("user{n}"), |p| (*p).to_owned())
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

/// The call that rings on `session`: `(DM, who calls, until when)`, or none.
pub fn set_ring(
    models: &Entity<ViewModels>,
    session: SessionId,
    ring: Option<(i64, i64, std::time::Instant)>,
    cx: &mut App,
) {
    let incoming = ring.map(|(channel, from, until)| IncomingCall {
        channel: id(channel, ChannelId::new),
        from: user(from),
        username: Arc::from(person_name(from)),
        until,
    });
    let calls = CallsView {
        incoming,
        ..CallsView::default()
    };
    set_calls(models, session, calls, cx);
}

/// `session`'s DM calls, as core sends them.
pub fn set_calls(models: &Entity<ViewModels>, session: SessionId, calls: CallsView, cx: &mut App) {
    let calls = Arc::new(calls);
    let group = DeltaGroup::new(session, Rev(101), vec![DeltaKind::CallsChanged { calls }]);
    models.update(cx, |m, cx| m.apply_group(group, cx));
}

/// Who is in the voice channel `channel` of `session`, and nobody anywhere
/// else.
pub fn set_voice(
    models: &Entity<ViewModels>,
    session: SessionId,
    channel: i64,
    people: &[i64],
    cx: &mut App,
) {
    let roster = people.iter().map(|n| voice_state(channel, *n)).collect();
    let group = DeltaGroup::new(
        session,
        Rev(102),
        vec![DeltaKind::VoiceRosterChanged {
            roster,
            counts: RosterCounts::default(),
        }],
    );
    models.update(cx, |m, cx| m.apply_group(group, cx));
}

fn voice_state(channel: i64, n: i64) -> VoiceStateRow {
    VoiceStateRow {
        channel_id: id(channel, ChannelId::new),
        user_id: user(n),
        muted: false,
        deafened: false,
        server_muted: false,
        server_deafened: false,
        camera: false,
        screenshare: false,
    }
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

/// Replaces the users blocked in `session` as core does.
pub fn set_blocks(
    models: &Entity<ViewModels>,
    session: SessionId,
    users: Vec<UserId>,
    cx: &mut App,
) {
    let group = DeltaGroup::new(
        session,
        Rev(101),
        vec![DeltaKind::BlocksChanged {
            users: users.into(),
        }],
    );
    models.update(cx, |m, cx| {
        m.apply_group(group, cx);
    });
}

fn inbox(session: SessionId, state: InboxState) -> DeltaGroup {
    DeltaGroup::new(session, Rev(101), vec![DeltaKind::DmInboxChanged { state }])
}

/// Says where `session`'s message request list stands, as core does.
pub fn set_inbox(models: &Entity<ViewModels>, session: SessionId, state: InboxState, cx: &mut App) {
    models.update(cx, |m, cx| {
        m.apply_group(inbox(session, state), cx);
    });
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
