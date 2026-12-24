//! Accumulator tests: the merge table rules, the never-split rule, the
//! session barrier, and the property test of section 4.4 (random event
//! sequences through the real reducer, merged and unmerged, give equal
//! view state).

use super::*;
use crate::delta::{DeltaGroup, DeltaKind, HistoryEdge, JumpLanding, WindowKey};
use crate::delta::{Rev, RosterCounts};
use crate::rows::{Byline, MemberRow, MemberTimeout, PresenceRow, RoleRow, RowState, UnreadRow};
use crate::rows::{MessageKey, MessageRow};
use crate::state::{DomainState, Me};
use owncord_proto::payloads::{
    ChatDeleted, ChatEdited, ChatMessage, ChatSendOk, MessagePage, ReadyChannel, Timestamp,
    UserStatus,
};
use owncord_proto::{ChannelId, SessionId};
use owncord_proto::{ClientMessageId, MessageId, RequestId, RoleId, UserId, WsErrorCode};
use std::sync::Arc;

const STATUSES: [UserStatus; 3] = [UserStatus::Online, UserStatus::Idle, UserStatus::Offline];
use proptest::prelude::*;

fn sid(n: u64) -> SessionId {
    SessionId::new(n).unwrap()
}

fn ch(n: i64) -> ChannelId {
    ChannelId::new(n).unwrap()
}

fn row(id: i64, text: &str) -> Arc<MessageRow> {
    Arc::new(MessageRow {
        key: MessageKey::Server(MessageId::new(id).unwrap()),
        channel: ch(1),
        author: UserId::new(1).unwrap(),
        author_name: Arc::from("a"),
        byline: Byline::Member,
        author_avatar: None,
        kind: None,
        content: Arc::from(text),
        rich: crate::rows::rich_of(text),
        timestamp: Arc::from("t"),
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
}

fn group(s: u64, rev: u64, kinds: Vec<DeltaKind>) -> DeltaGroup {
    DeltaGroup::new(sid(s), Rev(rev), kinds)
}

const W: WindowKey = WindowKey(match ChannelId::new(1) {
    Some(c) => c,
    None => panic!(),
});

#[test]
fn appended_then_replaced_becomes_appended_with_the_new_row() {
    let mut a = DeltaAccumulator::new();
    a.push(group(
        1,
        1,
        vec![DeltaKind::MessagesAppended {
            window: W,
            rows: vec![row(1, "a")],
        }],
    ));
    a.push(group(
        1,
        2,
        vec![DeltaKind::MessageReplaced {
            window: W,
            row: row(1, "b"),
        }],
    ));
    let all = a.take_all();
    assert_eq!(all.len(), 1);
    let DeltaKind::MessagesAppended { rows, .. } = &all[0].deltas[0].kind else {
        panic!()
    };
    assert_eq!(&*rows[0].content, "b");
}

#[test]
fn appended_then_removed_drops_both_and_replaced_then_removed_keeps_removed() {
    let mut a = DeltaAccumulator::new();
    a.push(group(
        1,
        1,
        vec![DeltaKind::MessagesAppended {
            window: W,
            rows: vec![row(1, "a")],
        }],
    ));
    a.push(group(
        1,
        2,
        vec![DeltaKind::MessageRemoved {
            window: W,
            key: row(1, "").key,
        }],
    ));
    assert!(a.take_all().is_empty());

    a.push(group(
        1,
        3,
        vec![DeltaKind::MessageReplaced {
            window: W,
            row: row(2, "x"),
        }],
    ));
    a.push(group(
        1,
        4,
        vec![DeltaKind::MessageReplaced {
            window: W,
            row: row(2, "y"),
        }],
    ));
    let all = a.take_all();
    assert_eq!(all.len(), 1, "replaced then replaced keeps the last");
    a.push(group(
        1,
        5,
        vec![DeltaKind::MessageReplaced {
            window: W,
            row: row(2, "z"),
        }],
    ));
    a.push(group(
        1,
        6,
        vec![DeltaKind::MessageRemoved {
            window: W,
            key: row(2, "").key,
        }],
    ));
    let all = a.take_all();
    assert_eq!(all.len(), 1);
    assert!(matches!(
        all[0].deltas[0].kind,
        DeltaKind::MessageRemoved { .. }
    ));
}

#[test]
fn snapshot_supersedes_window_deltas_and_session_end_supersedes_everything() {
    let mut a = DeltaAccumulator::new();
    a.push(group(
        1,
        1,
        vec![
            DeltaKind::MessagesAppended {
                window: W,
                rows: vec![row(1, "a")],
            },
            DeltaKind::TypingChanged {
                channel: ch(9),
                users: Arc::from(vec![]),
            },
        ],
    ));
    a.push(group(
        1,
        2,
        vec![DeltaKind::WindowSnapshot {
            window: W,
            rev: Rev(2),
            rows: Arc::from(vec![row(1, "a")]),
            stale: false,
        }],
    ));
    let all = a.take_all();
    assert_eq!(all.len(), 2, "the typing delta keeps its group");
    assert_eq!(all[0].deltas.len(), 1);

    a.push(group(
        1,
        3,
        vec![DeltaKind::MessagesAppended {
            window: W,
            rows: vec![row(2, "a")],
        }],
    ));
    a.push(group(
        2,
        1,
        vec![DeltaKind::MessagesAppended {
            window: W,
            rows: vec![row(3, "a")],
        }],
    ));
    a.push(group(1, 4, vec![DeltaKind::SessionEnded]));
    let all = a.take_all();
    assert_eq!(all.len(), 2);
    assert_eq!(all[0].session_id, sid(2));
    // Nothing of an ended session is accepted afterwards.
    assert!(
        a.push(group(
            1,
            5,
            vec![DeltaKind::ChannelRemoved { channel: ch(1) }]
        ))
        .dropped
    );
    assert!(a.is_empty());
}

#[test]
fn prepended_rows_merge_like_appended_ones() {
    let mut a = DeltaAccumulator::new();
    a.push(group(
        1,
        1,
        vec![DeltaKind::MessagesPrepended {
            window: W,
            rows: vec![row(1, "a"), row(2, "a")],
        }],
    ));
    a.push(group(
        1,
        2,
        vec![DeltaKind::MessageReplaced {
            window: W,
            row: row(2, "b"),
        }],
    ));
    a.push(group(
        1,
        3,
        vec![DeltaKind::MessageRemoved {
            window: W,
            key: row(1, "").key,
        }],
    ));
    let all = a.take_all();
    assert_eq!(all.len(), 1, "both later deltas merged into the prepend");
    let DeltaKind::MessagesPrepended { rows, .. } = &all[0].deltas[0].kind else {
        panic!()
    };
    assert_eq!(rows.len(), 1);
    assert_eq!(&*rows[0].content, "b");
}

#[test]
fn history_edges_are_last_write_wins_and_survive_a_snapshot() {
    let mut a = DeltaAccumulator::new();
    let edges = |older, newer| DeltaKind::HistoryChanged {
        window: W,
        older,
        newer,
    };
    a.push(group(
        1,
        1,
        vec![edges(HistoryEdge::Loading, HistoryEdge::End)],
    ));
    a.push(group(
        1,
        2,
        vec![
            DeltaKind::MessagesPrepended {
                window: W,
                rows: vec![row(1, "a")],
            },
            edges(HistoryEdge::More, HistoryEdge::End),
        ],
    ));
    a.push(group(
        1,
        3,
        vec![DeltaKind::WindowSnapshot {
            window: W,
            rev: Rev(3),
            rows: Arc::from(vec![row(1, "a")]),
            stale: false,
        }],
    ));
    let kinds: Vec<DeltaKind> = a
        .take_all()
        .into_iter()
        .flat_map(|g| g.deltas)
        .map(|d| d.kind)
        .collect();
    assert_eq!(kinds.len(), 2, "{kinds:?}");
    assert_eq!(kinds[0], edges(HistoryEdge::More, HistoryEdge::End));
    assert!(matches!(kinds[1], DeltaKind::WindowSnapshot { .. }));
}

#[test]
fn an_unload_is_a_barrier_for_later_replaces() {
    let mut a = DeltaAccumulator::new();
    a.push(group(
        1,
        1,
        vec![DeltaKind::MessagesAppended {
            window: W,
            rows: vec![row(1, "a")],
        }],
    ));
    a.push(group(
        1,
        2,
        vec![DeltaKind::MessagesUnloaded {
            window: W,
            keys: vec![row(1, "").key],
        }],
    ));
    a.push(group(
        1,
        3,
        vec![DeltaKind::MessageReplaced {
            window: W,
            row: row(1, "b"),
        }],
    ));
    let all = a.take_all();
    assert_eq!(all.len(), 3, "nothing merged across the unload");
    let mut view = DeltaView::default();
    view.apply_all(&all);
    assert!(view.windows[&W].is_empty());
}

#[test]
fn prepended_rows_count_towards_the_overflow_mark() {
    let mut a = DeltaAccumulator::new();
    let rows: Vec<_> = (1..=i64::try_from(WINDOW_OVERFLOW_ROWS).unwrap() + 1)
        .map(|i| row(i, "x"))
        .collect();
    let out = a.push(group(
        1,
        1,
        vec![DeltaKind::MessagesPrepended { window: W, rows }],
    ));
    assert_eq!(out.overflowed, vec![W]);
}

#[test]
fn groups_are_never_split_and_overflow_is_reported() {
    let mut a = DeltaAccumulator::new();
    let rows: Vec<_> = (1..=i64::try_from(WINDOW_OVERFLOW_ROWS).unwrap() + 1)
        .map(|i| row(i, "x"))
        .collect();
    let out = a.push(group(
        1,
        1,
        vec![
            DeltaKind::MessagesAppended { window: W, rows },
            DeltaKind::ChannelTreeChanged {
                channels: Arc::from(vec![]),
            },
        ],
    ));
    assert_eq!(out.overflowed, vec![W]);
    let all = a.take_all();
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].deltas.len(), 2);
}

#[test]
fn member_removed_supersedes_member_and_presence() {
    let mut a = DeltaAccumulator::new();
    let u = UserId::new(4).unwrap();
    a.push(group(
        1,
        1,
        vec![DeltaKind::MemberChanged {
            row: Arc::new(MemberRow::new(u, "n")),
        }],
    ));
    a.push(group(
        1,
        2,
        vec![DeltaKind::PresenceChanged {
            user: u,
            presence: Arc::new(PresenceRow::new(UserStatus::Online)),
        }],
    ));
    a.push(group(1, 3, vec![DeltaKind::MemberRemoved { user: u }]));
    let all = a.take_all();
    assert_eq!(all.len(), 1);
    assert!(matches!(
        all[0].deltas[0].kind,
        DeltaKind::MemberRemoved { .. }
    ));
}

#[test]
fn members_snapshot_supersedes_member_and_presence_but_not_typing() {
    let mut a = DeltaAccumulator::new();
    let u = UserId::new(4).unwrap();
    a.push(group(
        1,
        1,
        vec![
            DeltaKind::MemberChanged {
                row: Arc::new(MemberRow::new(u, "old")),
            },
            DeltaKind::PresenceChanged {
                user: u,
                presence: Arc::new(PresenceRow::new(UserStatus::Online)),
            },
            DeltaKind::TypingChanged {
                channel: W.0,
                users: Arc::from([u]),
            },
        ],
    ));
    // Another session's member deltas stay.
    a.push(group(2, 1, vec![DeltaKind::MemberRemoved { user: u }]));
    a.push(group(
        1,
        2,
        vec![DeltaKind::MembersSnapshot {
            members: Arc::from([(
                Arc::new(MemberRow::new(u, "new")),
                Arc::new(PresenceRow::new(UserStatus::Idle)),
            )]),
        }],
    ));
    let all = a.take_all();
    let kinds: Vec<&DeltaKind> = all
        .iter()
        .flat_map(|g| g.deltas.iter().map(|d| &d.kind))
        .collect();
    assert_eq!(kinds.len(), 3, "{kinds:?}");
    assert!(matches!(kinds[0], DeltaKind::TypingChanged { .. }));
    assert!(matches!(kinds[1], DeltaKind::MemberRemoved { .. }));
    assert!(matches!(kinds[2], DeltaKind::MembersSnapshot { .. }));
}

#[test]
fn unread_is_last_write_wins_per_channel_and_dropped_with_the_channel() {
    let mut a = DeltaAccumulator::new();
    let other = ChannelId::new(77).unwrap();
    let unread = |channel, n| DeltaKind::UnreadChanged {
        channel,
        unread: UnreadRow {
            unread: n,
            ..UnreadRow::default()
        },
    };
    a.push(group(1, 1, vec![unread(W.0, 1), unread(other, 1)]));
    a.push(group(1, 2, vec![unread(W.0, 2)]));
    let all = a.take_all();
    let kinds: Vec<&DeltaKind> = all
        .iter()
        .flat_map(|g| g.deltas.iter().map(|d| &d.kind))
        .collect();
    assert_eq!(kinds, vec![&unread(other, 1), &unread(W.0, 2)]);

    a.push(group(1, 3, vec![unread(W.0, 3), unread(other, 3)]));
    a.push(group(
        1,
        4,
        vec![DeltaKind::ChannelRemoved { channel: W.0 }],
    ));
    let all = a.take_all();
    let kinds: Vec<&DeltaKind> = all
        .iter()
        .flat_map(|g| g.deltas.iter().map(|d| &d.kind))
        .collect();
    assert_eq!(
        kinds,
        vec![
            &unread(other, 3),
            &DeltaKind::ChannelRemoved { channel: W.0 }
        ]
    );
}

#[test]
fn whole_value_kinds_are_last_write_wins_per_kind() {
    let mut a = DeltaAccumulator::new();
    let pins = |c: i64| DeltaKind::SidebarPinsChanged {
        channels: Arc::from([ch(c)]),
    };
    let emoji = DeltaKind::EmojiChanged {
        emoji: Arc::from([]),
    };
    a.push(group(1, 1, vec![pins(1), emoji.clone()]));
    a.push(group(1, 2, vec![pins(2)]));
    a.push(group(2, 1, vec![pins(3)]));
    let all = a.take_all();
    let kinds: Vec<&DeltaKind> = all
        .iter()
        .flat_map(|g| g.deltas.iter().map(|d| &d.kind))
        .collect();
    assert_eq!(kinds, vec![&emoji, &pins(2), &pins(3)], "per session");
}

#[test]
fn roles_and_timeouts_are_last_write_wins() {
    let mut a = DeltaAccumulator::new();
    let role = |name: &str| DeltaKind::RolesChanged {
        roles: Arc::from([Arc::new(RoleRow::new(RoleId::new(1).unwrap(), name, 0))]),
    };
    let none = DeltaKind::TimeoutsChanged {
        timeouts: Arc::from([]),
    };
    a.push(group(1, 1, vec![role("a"), none.clone()]));
    a.push(group(1, 2, vec![role("b"), none.clone()]));
    let all = a.take_all();
    let kinds: Vec<&DeltaKind> = all
        .iter()
        .flat_map(|g| g.deltas.iter().map(|d| &d.kind))
        .collect();
    assert_eq!(kinds, vec![&role("b"), &none]);
}

#[test]
fn dm_requests_are_last_write_wins_and_the_session_end_clears_them() {
    fn item(id: i64) -> Arc<crate::rows::RequestRow> {
        let mut s = crate::state::RequestState::new();
        let read = s.begin_read();
        let item: owncord_proto::payloads::DmRequestItem =
            serde_json::from_value(serde_json::json!({"id": id, "channel_id": id + 100,
                "sender": {"id": 9, "username": "s"}}))
            .unwrap();
        s.apply_list(read, &[item]);
        s.get(owncord_proto::DmRequestId::new(id).unwrap())
            .unwrap()
            .clone()
    }
    let with = |ids: &[i64]| DeltaKind::DmRequestsChanged {
        requests: ids.iter().map(|i| item(*i)).collect(),
    };
    let mut a = DeltaAccumulator::new();
    a.push(group(1, 1, vec![with(&[1, 2])]));
    a.push(group(1, 2, vec![with(&[2])]));
    let all = a.take_all();
    let kinds: Vec<&DeltaKind> = all
        .iter()
        .flat_map(|g| g.deltas.iter().map(|d| &d.kind))
        .collect();
    assert_eq!(kinds, vec![&with(&[2])]);

    let mut view = DeltaView::default();
    view.apply_all(all.iter());
    assert_eq!(view.dm_requests.len(), 1);
    view.apply_group(&group(1, 3, vec![DeltaKind::SessionEnded]));
    assert!(view.dm_requests.is_empty());
}

#[test]
fn blocks_are_last_write_wins_and_the_session_end_clears_them() {
    let with = |ids: &[i64]| DeltaKind::BlocksChanged {
        users: ids
            .iter()
            .map(|i| owncord_proto::UserId::new(*i).unwrap())
            .collect(),
    };
    let mut a = DeltaAccumulator::new();
    a.push(group(1, 1, vec![with(&[1, 2])]));
    a.push(group(1, 2, vec![with(&[2])]));
    let all = a.take_all();
    assert_eq!(all.iter().map(|g| g.deltas.len()).sum::<usize>(), 1);
    let mut view = DeltaView::default();
    view.apply_all(all.iter());
    assert_eq!(view.blocks.len(), 1);
    view.apply_group(&group(1, 3, vec![DeltaKind::SessionEnded]));
    assert!(view.blocks.is_empty());
}

// ---- property test -------------------------------------------------------

#[derive(Debug, Clone)]
enum Ev {
    Message {
        id: i64,
        channel: i64,
        author: i64,
        text: u8,
    },
    Edit {
        id: i64,
        channel: i64,
        text: u8,
    },
    Delete {
        id: i64,
        channel: i64,
    },
    Send {
        channel: i64,
    },
    SendOk {
        entry: usize,
        id: i64,
    },
    Echo {
        entry: usize,
        id: i64,
    },
    Refuse {
        entry: usize,
    },
    ChannelDelete {
        channel: i64,
    },
    ChannelUpsert {
        channel: i64,
        pos: i64,
    },
    Snapshot {
        channel: i64,
        ids: Vec<i64>,
    },
    Presence {
        user: i64,
        status: u8,
    },
    Typing {
        channel: i64,
        users: Vec<i64>,
    },
    Member {
        user: i64,
        name: u8,
    },
    MemberGone {
        user: i64,
    },
    /// Starts an older or newer history page.
    PageBegin {
        channel: i64,
        older: bool,
    },
    /// Finishes a started page with these ids (filtered by the reducer).
    PageEnd {
        page: usize,
        ids: Vec<i64>,
        more: bool,
    },
    Release {
        channel: i64,
    },
    Members {
        users: Vec<(i64, u8)>,
    },
    Roles {
        names: Vec<u8>,
    },
    Timeouts {
        users: Vec<i64>,
    },
    Unread {
        channel: i64,
        count: u32,
    },
    Pins {
        channels: Vec<i64>,
    },
    Drain,
}

fn ev() -> impl Strategy<Value = Ev> {
    prop_oneof![
        4 => (1_i64..40, 1_i64..4, 1_i64..4, any::<u8>()).prop_map(|(id, channel, author, text)| Ev::Message { id, channel, author, text }),
        2 => (1_i64..40, 1_i64..4, any::<u8>()).prop_map(|(id, channel, text)| Ev::Edit { id, channel, text }),
        2 => (1_i64..40, 1_i64..4).prop_map(|(id, channel)| Ev::Delete { id, channel }),
        2 => (1_i64..4).prop_map(|channel| Ev::Send { channel }),
        2 => (0_usize..8, 40_i64..60).prop_map(|(entry, id)| Ev::SendOk { entry, id }),
        1 => (0_usize..8, 40_i64..60).prop_map(|(entry, id)| Ev::Echo { entry, id }),
        1 => (0_usize..8).prop_map(|entry| Ev::Refuse { entry }),
        1 => (1_i64..4).prop_map(|channel| Ev::ChannelDelete { channel }),
        1 => (1_i64..6, 0_i64..3).prop_map(|(channel, pos)| Ev::ChannelUpsert { channel, pos }),
        1 => (1_i64..4, proptest::collection::vec(1_i64..40, 0..6)).prop_map(|(channel, ids)| Ev::Snapshot { channel, ids }),
        2 => (1_i64..5, 0_u8..3).prop_map(|(user, status)| Ev::Presence { user, status }),
        2 => (1_i64..4, proptest::collection::vec(1_i64..5, 0..3)).prop_map(|(channel, users)| Ev::Typing { channel, users }),
        1 => (1_i64..5, any::<u8>()).prop_map(|(user, name)| Ev::Member { user, name }),
        1 => (1_i64..5).prop_map(|user| Ev::MemberGone { user }),
        1 => (1_i64..4, any::<bool>()).prop_map(|(channel, older)| Ev::PageBegin { channel, older }),
        2 => (0_usize..4, proptest::collection::vec(1_i64..40, 0..8), any::<bool>()).prop_map(|(page, ids, more)| Ev::PageEnd { page, ids, more }),
        1 => (1_i64..4).prop_map(|channel| Ev::Release { channel }),
        1 => proptest::collection::vec((1_i64..5, 0_u8..3), 0..4).prop_map(|users| Ev::Members { users }),
        1 => proptest::collection::vec(any::<u8>(), 0..3).prop_map(|names| Ev::Roles { names }),
        1 => proptest::collection::vec(1_i64..5, 0..3).prop_map(|users| Ev::Timeouts { users }),
        2 => (1_i64..4, 0_u32..5).prop_map(|(channel, count)| Ev::Unread { channel, count }),
        1 => proptest::collection::vec(1_i64..5, 0..3).prop_map(|channels| Ev::Pins { channels }),
        2 => Just(Ev::Drain),
    ]
}

fn wire_msg(
    id: i64,
    channel: i64,
    author: i64,
    text: &str,
    cmid: Option<ClientMessageId>,
) -> ChatMessage {
    let mut m: ChatMessage = serde_json::from_value(serde_json::json!({
        "id": id, "channel_id": channel,
        "user": {"id": author, "username": format!("u{author}")},
        "content": text, "timestamp": "2026-12-16T00:00:00Z"
    }))
    .unwrap();
    m.client_message_id = cmid;
    m
}

fn wire_channel(id: i64, pos: i64) -> ReadyChannel {
    serde_json::from_value(serde_json::json!({
        "id": id, "name": format!("c{id}"), "type": "text", "position": pos
    }))
    .unwrap()
}

struct Harness {
    state: DomainState,
    rev: Rev,
    acc: DeltaAccumulator,
    merged: DeltaView,
    unmerged: DeltaView,
    sent: Vec<(ClientMessageId, RequestId)>,
    pages: Vec<crate::state::PageTicket>,
}

impl Harness {
    fn new() -> Self {
        let mut state = DomainState::new();
        state.set_me(Me {
            id: UserId::new(1).unwrap(),
            name: Arc::from("me"),
        });
        for c in 1..4 {
            state.open_window(WindowKey(ch(c)), false);
        }
        Self {
            state,
            rev: Rev::default(),
            acc: DeltaAccumulator::new(),
            merged: DeltaView::default(),
            unmerged: DeltaView::default(),
            sent: Vec::new(),
            pages: Vec::new(),
        }
    }

    fn emit(&mut self, kinds: Vec<DeltaKind>) {
        if kinds.is_empty() {
            return;
        }
        let g = DeltaGroup::new(sid(1), self.rev, kinds);
        self.unmerged.apply_group(&g);
        let out = self.acc.push(g);
        for w in out.overflowed {
            self.rev = self.rev.next();
            let snap = DeltaGroup::new(sid(1), self.rev, vec![self.state.snapshot(w, self.rev)]);
            self.unmerged.apply_group(&snap);
            self.acc.push(snap);
        }
    }

    fn run(&mut self, e: &Ev) {
        self.rev = self.rev.next();
        let r = self.rev;
        let text = |t: &u8| format!("t{}", t % 4);
        let kinds = match e {
            Ev::Message {
                id,
                channel,
                author,
                text: t,
            } => {
                let m = wire_msg(*id, *channel, *author, &text(t), None);
                self.state.apply_chat_message(&m, r)
            }
            Ev::Edit {
                id,
                channel,
                text: t,
            } => {
                let e: ChatEdited = serde_json::from_value(serde_json::json!({
                    "message_id": id, "channel_id": channel, "content": text(t), "edited_at": "e"
                }))
                .unwrap();
                self.state.apply_chat_edited(&e)
            }
            Ev::Delete { id, channel } => self.state.apply_chat_deleted(&ChatDeleted {
                message_id: MessageId::new(*id).unwrap(),
                channel_id: ch(*channel),
            }),
            Ev::Send { channel } => {
                let n = u8::try_from(self.sent.len() % 250).unwrap();
                match self.state.outbox_mut().enqueue(
                    ch(*channel),
                    "hello",
                    1_800_000_000_000,
                    [n; 16],
                ) {
                    Ok(id) => {
                        let req = RequestId::from_random_bytes([n.wrapping_add(1); 16]);
                        self.state
                            .outbox_mut()
                            .frame_for(id, req, tokio::time::Instant::now());
                        self.sent.push((id, req));
                        self.state.echo_appended(id, ch(*channel))
                    }
                    Err(_) => Vec::new(),
                }
            }
            Ev::SendOk { entry, id } => match self.sent.get(*entry).copied() {
                Some((cmid, req)) => {
                    let ok = ChatSendOk {
                        message_id: MessageId::new(*id).unwrap(),
                        timestamp: Timestamp("t".into()),
                        client_message_id: Some(cmid),
                        deduplicated: false,
                        skipped_attachment_ids: Vec::new(),
                    };
                    self.state.apply_chat_send_ok(&ok, Some(req), r)
                }
                None => Vec::new(),
            },
            Ev::Echo { entry, id } => match self.sent.get(*entry).copied() {
                Some((cmid, _)) => {
                    let channel = self.state.outbox_channel(cmid).map_or(1, ChannelId::get);
                    let m = wire_msg(*id, channel, 1, "hello", Some(cmid));
                    self.state.apply_chat_message(&m, r)
                }
                None => Vec::new(),
            },
            Ev::Refuse { entry } => match self.sent.get(*entry).copied() {
                Some((_, req)) => match self.state.refuse_send(req, Some(WsErrorCode::SlowMode)) {
                    Some((id, c)) => self.state.echo_changed(id, c),
                    None => Vec::new(),
                },
                None => Vec::new(),
            },
            Ev::ChannelDelete { channel } => self.state.apply_channel_delete(ch(*channel)),
            Ev::ChannelUpsert { channel, pos } => self
                .state
                .apply_channel_upsert(&wire_channel(*channel, *pos)),
            Ev::Snapshot { channel, ids } => {
                let w = WindowKey(ch(*channel));
                match self.state.begin_fetch(w) {
                    Some(t) => {
                        let page = MessagePage {
                            messages: ids
                                .iter()
                                .map(|i| wire_msg(*i, *channel, 2, "h", None))
                                .collect(),
                            has_more: false,
                        };
                        self.state.finish_fetch(t, &[page], true, true, r)
                    }
                    None => Vec::new(),
                }
            }
            Ev::PageBegin { channel, older } => {
                let dir = if *older {
                    crate::state::PageDir::Older
                } else {
                    crate::state::PageDir::Newer
                };
                match self.state.begin_page(WindowKey(ch(*channel)), dir) {
                    Some((t, d)) => {
                        self.pages.push(t);
                        d
                    }
                    None => Vec::new(),
                }
            }
            Ev::PageEnd { page, ids, more } => {
                if self.pages.is_empty() {
                    Vec::new()
                } else {
                    let t = self.pages.remove(page % self.pages.len());
                    let page = MessagePage {
                        messages: ids
                            .iter()
                            .map(|i| wire_msg(*i, t.window.0.get(), 2, "h", None))
                            .collect(),
                        has_more: *more,
                    };
                    self.state.finish_page(t, Ok(&page)).deltas
                }
            }
            Ev::Release { channel } => self.state.release_history(WindowKey(ch(*channel))),
            Ev::Presence { user, status } => vec![DeltaKind::PresenceChanged {
                user: UserId::new(*user).unwrap(),
                presence: Arc::new(PresenceRow::new(
                    STATUSES[*status as usize % STATUSES.len()],
                )),
            }],
            Ev::Typing { channel, users } => vec![DeltaKind::TypingChanged {
                channel: ch(*channel),
                users: users
                    .iter()
                    .map(|u| UserId::new(*u).unwrap())
                    .collect::<Vec<_>>()
                    .into(),
            }],
            Ev::Member { user, name } => vec![DeltaKind::MemberChanged {
                row: Arc::new(MemberRow::new(
                    UserId::new(*user).unwrap(),
                    &format!("n{name}"),
                )),
            }],
            Ev::MemberGone { user } => vec![DeltaKind::MemberRemoved {
                user: UserId::new(*user).unwrap(),
            }],
            Ev::Members { users } => vec![DeltaKind::MembersSnapshot {
                members: users
                    .iter()
                    .map(|(u, st)| {
                        (
                            Arc::new(MemberRow::new(UserId::new(*u).unwrap(), "m")),
                            Arc::new(PresenceRow::new(STATUSES[*st as usize % STATUSES.len()])),
                        )
                    })
                    .collect::<Vec<_>>()
                    .into(),
            }],
            Ev::Roles { names } => vec![DeltaKind::RolesChanged {
                roles: names
                    .iter()
                    .enumerate()
                    .map(|(i, n)| {
                        Arc::new(RoleRow::new(
                            RoleId::new(i64::try_from(i).unwrap() + 1).unwrap(),
                            &format!("r{n}"),
                            0,
                        ))
                    })
                    .collect::<Vec<_>>()
                    .into(),
            }],
            Ev::Timeouts { users } => vec![DeltaKind::TimeoutsChanged {
                timeouts: users
                    .iter()
                    .map(|u| MemberTimeout::new(UserId::new(*u).unwrap(), 1_800_000_000_000))
                    .collect::<Vec<_>>()
                    .into(),
            }],
            Ev::Unread { channel, count } => vec![DeltaKind::UnreadChanged {
                channel: ch(*channel),
                unread: UnreadRow {
                    unread: *count,
                    ..UnreadRow::default()
                },
            }],
            Ev::Pins { channels } => vec![DeltaKind::SidebarPinsChanged {
                channels: channels.iter().map(|c| ch(*c)).collect::<Vec<_>>().into(),
            }],
            Ev::Drain => {
                let groups = self.acc.take_all();
                self.merged.apply_all(groups.iter());
                Vec::new()
            }
        };
        self.emit(kinds);
    }

    fn finish(&mut self) {
        let groups = self.acc.take_all();
        self.merged.apply_all(groups.iter());
        // An append merged away with its remove never creates the window's
        // entry in the merged view; an empty list and none show the same
        // (G-221).
        for v in [&mut self.merged, &mut self.unmerged] {
            v.windows.retain(|_, rows| !rows.is_empty());
        }
    }
}

// 256 cases by default; the nightly run raises it with PROPTEST_CASES.
proptest! {
    #[test]
    fn merged_and_unmerged_application_agree(events in proptest::collection::vec(ev(), 1..120), end in any::<bool>()) {
        let mut h = Harness::new();
        for e in &events {
            h.run(e);
        }
        if end {
            h.rev = h.rev.next();
            let g = DeltaGroup::new(sid(1), h.rev, vec![DeltaKind::SessionEnded]);
            h.unmerged.apply_group(&g);
            h.acc.push(g);
        }
        h.finish();
        prop_assert_eq!(&h.merged, &h.unmerged);
        if !end {
            // What the view shows is what the reducer holds. Compared as
            // sets: a reconciled echo keeps its place in the view by design
            // (4.6), which can differ from id order.
            for c in 1..4 {
                let w = WindowKey(ch(c));
                if let Some(win) = h.state.window(w) {
                    let held: Vec<i64> = win.rows().filter_map(|r| r.server_id()).map(owncord_proto::MessageId::get).collect();
                    let mut shown = h.merged.server_ids(w);
                    shown.sort_unstable();
                    prop_assert_eq!(shown, held, "window {}", c);
                }
            }
        }
    }

    /// The harness does exercise merging (guards against a vacuous pass).
    #[test]
    fn merging_happens(seed in 0_u64..1) {
        let _ = seed;
        let mut h = Harness::new();
        for id in 1..30 {
            h.run(&Ev::Message { id, channel: 1, author: 2, text: 0 });
            h.run(&Ev::Edit { id, channel: 1, text: 1 });
            h.run(&Ev::Presence { user: 1, status: u8::try_from(id % 3).unwrap() });
        }
        h.finish();
        prop_assert!(h.acc.merged_count() > 50, "{}", h.acc.merged_count());
        prop_assert_eq!(&h.merged, &h.unmerged);
    }
}

/// A retried send is placed after a message that is deleted before the
/// deltas are drained: merging must not take that message away first.
#[test]
fn a_removal_is_not_merged_across_the_echo_it_places() {
    let mut h = Harness::new();
    let events = [
        Ev::Send { channel: 2 },
        Ev::Send { channel: 2 },
        Ev::Message {
            id: 35,
            channel: 2,
            author: 1,
            text: 0,
        },
        Ev::SendOk { entry: 0, id: 40 },
        Ev::Delete { id: 35, channel: 2 },
    ];
    for e in &events {
        h.run(e);
    }
    h.finish();
    assert_eq!(h.merged, h.unmerged);
}

#[test]
fn a_closed_gate_admits_only_the_barrier() {
    let s = SessionId::new(9).unwrap();
    let mut acc = DeltaAccumulator::new();
    acc.close_gate(s);
    let out = acc.push(DeltaGroup::new(
        s,
        Rev(1),
        vec![DeltaKind::ChannelRemoved {
            channel: ChannelId::new(1).unwrap(),
        }],
    ));
    assert!(out.dropped);
    assert!(acc.is_empty());
    let out = acc.push(DeltaGroup::new(s, Rev(2), vec![DeltaKind::SessionEnded]));
    assert!(!out.dropped);
    assert_eq!(acc.group_count(), 1);
}

/// Two roster changes before a drain leave one delta: the later roster.
#[test]
fn two_roster_changes_before_a_drain_leave_the_later() {
    use owncord_proto::payloads::VoiceStateRow;
    let row = |muted| VoiceStateRow {
        channel_id: ch(10),
        user_id: UserId::new(2).unwrap(),
        muted,
        deafened: false,
        server_muted: false,
        server_deafened: false,
        camera: false,
        screenshare: false,
    };
    let mut a = DeltaAccumulator::new();
    for (rev, muted) in [(1, false), (2, true)] {
        a.push(group(
            1,
            rev,
            vec![DeltaKind::VoiceRosterChanged {
                roster: Arc::from([row(muted)]),
                counts: RosterCounts::default(),
            }],
        ));
    }
    let all = a.take_all();
    let rosters: Vec<&DeltaKind> = all
        .iter()
        .flat_map(|g| g.deltas.iter().map(|d| &d.kind))
        .collect();
    assert_eq!(rosters.len(), 1, "{rosters:?}");
    let DeltaKind::VoiceRosterChanged { roster, .. } = rosters[0] else {
        panic!()
    };
    assert!(roster[0].muted, "the later");
}

#[test]
fn a_jump_answer_is_last_write_wins_and_survives_a_snapshot() {
    let mut a = DeltaAccumulator::new();
    let jump = |n, landing| DeltaKind::JumpTarget {
        window: W,
        message: owncord_proto::MessageId::new(n).unwrap(),
        landing,
    };
    let snap = |rev| DeltaKind::WindowSnapshot {
        window: W,
        rev: Rev(rev),
        rows: Arc::from(vec![row(1, "a")]),
        stale: false,
    };
    a.push(group(1, 1, vec![snap(1), jump(1, JumpLanding::Gone)]));
    a.push(group(1, 2, vec![snap(2), jump(1, JumpLanding::Found)]));
    a.push(group(1, 3, vec![snap(3)]));
    let kinds: Vec<DeltaKind> = a
        .take_all()
        .into_iter()
        .flat_map(|g| g.deltas)
        .map(|d| d.kind)
        .collect();
    assert_eq!(
        kinds,
        [snap(3), jump(1, JumpLanding::Found)],
        "answered after its rows"
    );

    // A snapshot without the found message (the reader went to the
    // present) drops the answer.
    let gone = DeltaKind::WindowSnapshot {
        window: W,
        rev: Rev(5),
        rows: Arc::from(vec![row(9, "z")]),
        stale: false,
    };
    a.push(group(1, 4, vec![snap(4), jump(1, JumpLanding::Found)]));
    a.push(group(1, 5, vec![gone.clone()]));
    let kinds: Vec<DeltaKind> = a
        .take_all()
        .into_iter()
        .flat_map(|g| g.deltas)
        .map(|d| d.kind)
        .collect();
    assert_eq!(kinds, [gone]);
}
