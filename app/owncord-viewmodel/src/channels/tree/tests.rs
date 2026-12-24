//! Tests of `channel_tree`.

use owncord_client::types::{NotificationLevel, Rev, ServerPolicies};

use super::*;

pub(crate) fn row(
    id: i64,
    name: &str,
    kind: ChannelKind,
    cat: Option<(i64, &str, i64)>,
    pos: i64,
) -> Arc<ChannelRow> {
    Arc::new(ChannelRow {
        id: ChannelId::new(id).unwrap(),
        name: Arc::from(name),
        kind,
        category_id: cat.map(|c| CategoryId::new(c.0).unwrap()),
        category: cat.map(|c| Arc::from(c.1)),
        category_position: cat.map_or(0, |c| c.2),
        position: pos,
        topic: None,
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

/// A manager's sidebar follows the server's list: an empty category has
/// its place, one the list does not have yet stays, and the list of
/// another session does not count.
#[test]
fn a_manager_sees_every_category() {
    let session = SessionId::new(1).unwrap();
    let mut t = ChannelTree::new();
    let list = |ids: &[(i64, &str)]| DeltaKind::CategoriesChanged {
        categories: (ids.iter().zip(0..))
            .map(|((id, name), position)| {
                Arc::new(CategoryRow {
                    id: CategoryId::new(*id).unwrap(),
                    name: Arc::from(*name),
                    position,
                })
            })
            .collect(),
    };
    let apply = |t: &mut ChannelTree, session_id, kind| {
        t.apply(&Delta {
            session_id,
            rev: Rev(1),
            kind,
        })
    };
    // Before the channels.
    apply(&mut t, session, list(&[(7, "Empty"), (5, "B"), (4, "A")]));
    let channels = Arc::from(vec![
        row(1, "loose", ChannelKind::Text, None, 0),
        row(2, "a", ChannelKind::Text, Some((4, "A", 0)), 0),
        row(3, "b", ChannelKind::Text, Some((5, "B", 1)), 0),
        row(6, "new", ChannelKind::Text, Some((8, "New", 2)), 0),
    ]);
    apply(&mut t, session, DeltaKind::ChannelTreeChanged { channels });
    let none = &SidebarPins::new();
    let shown = |t: &ChannelTree| {
        let groups = t.managed_sidebar(none);
        names(&groups)
            .into_iter()
            .map(|(name, _)| name.unwrap_or_default())
            .collect::<Vec<_>>()
    };
    assert_eq!(shown(&t), ["", "Empty", "B", "A", "New"]);
    let id = |n| CategoryId::new(n).unwrap();
    assert_eq!(t.category_moved(id(7), false), None);
    assert_eq!(t.category_moved(id(8), true), None, "not in the list");
    let moved = t.category_moved(id(5), true);
    assert_eq!(moved, Some([7, 4, 5].map(id).to_vec()));

    let other = SessionId::new(2).unwrap();
    apply(&mut t, other, list(&[(9, "Other")]));
    assert_eq!(shown(&t), ["", "A", "B", "New"]);
}

fn names(groups: &[ChannelGroup]) -> Vec<(Option<String>, Vec<String>)> {
    groups
        .iter()
        .map(|g| {
            (
                g.name.as_deref().map(str::to_owned),
                g.channels.iter().map(|c| c.name.to_string()).collect(),
            )
        })
        .collect()
}

#[test]
fn groups_follow_the_current_client_order() {
    use ChannelKind::{Text, Voice};
    let rows = vec![
        row(5, "lounge", Voice, None, 0),
        row(1, "general", Text, None, 2),
        row(2, "rules", Text, None, 1),
        row(7, "dev-voice", Voice, Some((9, "Dev", 2)), 0),
        row(6, "dev", Text, Some((9, "Dev", 2)), 1),
        row(8, "art", Text, Some((3, "Art", 1)), 0),
        row(9, "mystery", ChannelKind::Unknown, None, 0),
    ];
    let g = group_channels(&rows);
    assert_eq!(
        names(&g),
        vec![
            (None, vec!["rules".into(), "general".into()]),
            (None, vec!["lounge".into()]),
            (Some("Art".into()), vec!["art".into()]),
            (Some("Dev".into()), vec!["dev".into(), "dev-voice".into()]),
        ]
    );
    assert_eq!(g[1].key, GroupKey::VoiceFallback);
}

/// The pins of session 1.
fn pins(ids: &[i64]) -> SidebarPins {
    let mut policies = ServerPolicies::default();
    policies.sidebar_pins = true;
    let channels = ids.iter().filter_map(|id| ChannelId::new(*id)).collect();
    let mut pins = SidebarPins::new();
    for kind in [
        DeltaKind::PoliciesChanged {
            policies: Arc::new(policies),
        },
        DeltaKind::SidebarPinsChanged { channels },
    ] {
        pins.apply(&Delta {
            session_id: SessionId::new(1).unwrap(),
            rev: Rev(1),
            kind,
        });
    }
    pins
}

#[test]
fn pinned_channels_come_first_and_leave_their_groups() {
    use ChannelKind::{Text, Voice};
    let rows = vec![
        row(1, "general", Text, None, 0),
        row(6, "dev", Text, Some((9, "Dev", 2)), 0),
        row(7, "dev-voice", Voice, Some((9, "Dev", 2)), 1),
        row(8, "art", Text, Some((3, "Art", 1)), 0),
    ];
    let mut t = ChannelTree::new();
    t.apply(&Delta {
        session_id: SessionId::new(1).unwrap(),
        rev: Rev(1),
        kind: DeltaKind::ChannelTreeChanged {
            channels: Arc::from(rows),
        },
    });
    let list = |ids: &[i64]| names(&t.sidebar(&pins(ids)));
    let own = names(t.groups());
    assert_eq!(list(&[]), own);
    assert_eq!(list(&[99, 100]), own, "no channel of this tree");

    let some = |n: &str| Some(n.to_owned());
    assert_eq!(
        list(&[7, 99, 1, 8]),
        vec![
            (
                None,
                vec!["dev-voice".into(), "general".into(), "art".into()]
            ),
            (some("Art"), vec![]),
            (some("Dev"), vec!["dev".into()]),
        ],
        "in pin order, and an emptied category keeps its header"
    );
    assert_eq!(names(t.groups()), own, "the tree itself stays");

    let step = |from: i64, folded: Option<GroupKey>| {
        let shut = |k: &GroupKey| Some(k) == folded.as_ref();
        t.step_text_channel(ChannelId::new(from), 1, &pins(&[8, 1]), shut, |_| true)
    };
    assert_eq!(
        step(8, None),
        ChannelId::new(1),
        "as the sidebar draws them"
    );
    assert_eq!(step(1, None), ChannelId::new(6));
    assert_eq!(step(6, Some(GroupKey::Pinned)), ChannelId::new(6));
    assert_eq!(t.first_text_channel(), ChannelId::new(1));
}

/// The sidebar is built for each drawing: a long list of pins costs no
/// more than one look at each channel.
#[test]
fn many_channels_and_pins_are_sorted_in_one_pass() {
    let named = |id| row(id, "c", ChannelKind::Text, Some((id, "Cat", id)), 0);
    let mut t = ChannelTree::new();
    t.apply(&Delta {
        session_id: SessionId::new(1).unwrap(),
        rev: Rev(1),
        kind: DeltaKind::ChannelTreeChanged {
            channels: (1..=20_000).map(named).collect(),
        },
    });
    let far: Vec<i64> = (19_999..120_000).rev().collect();
    let groups = t.sidebar(&pins(&far));
    let first: Vec<i64> = groups[0].channels.iter().map(|c| c.id.get()).collect();
    assert_eq!(first, [20_000, 19_999]);
    assert_eq!(groups.len(), 20_001);
}

#[test]
fn deltas_replace_remove_and_end() {
    let s = SessionId::new(1).unwrap();
    let mut t = ChannelTree::new();
    let rows: Arc<[Arc<ChannelRow>]> = Arc::from(vec![
        row(1, "general", ChannelKind::Text, None, 0),
        row(2, "random", ChannelKind::Text, None, 1),
        row(10, "Voice", ChannelKind::Voice, None, 2),
    ]);
    let d = |kind| Delta {
        session_id: s,
        rev: Rev(1),
        kind,
    };
    assert!(t.apply(&d(DeltaKind::ChannelTreeChanged {
        channels: Arc::clone(&rows)
    })));
    assert!(
        !t.apply(&d(DeltaKind::ChannelTreeChanged { channels: rows })),
        "same Arc"
    );
    assert_eq!(t.first_text_channel(), ChannelId::new(1));
    let c2 = ChannelId::new(2).unwrap();
    let open = |_: &GroupKey| false;
    let none = &SidebarPins::new();
    assert_eq!(
        t.step_text_channel(ChannelId::new(1), 1, none, open, |_| true),
        Some(c2)
    );
    assert_eq!(
        t.step_text_channel(Some(c2), 1, none, open, |_| true),
        ChannelId::new(1),
        "wraps"
    );
    assert_eq!(
        t.step_text_channel(None, -1, none, open, |_| true),
        Some(c2)
    );
    let shut = |k: &GroupKey| *k == GroupKey::Uncategorized;
    assert_eq!(t.step_text_channel(Some(c2), 1, none, shut, |_| true), None);
    let v = ChannelId::new(10).unwrap();
    let mira = VoiceParticipant {
        user: UserId::new(3).unwrap(),
        name: Arc::from("Mira"),
        speaking: false,
        camera: false,
        live: false,
        music: false,
        heard: false,
        doing: None,
        silence: None,
        shield: None,
    };
    assert!(t.set_voice(HashMap::from([(v, vec![mira])])));
    assert_eq!(t.voice_participants(v).len(), 1);
    assert_eq!(
        t.voice_places(),
        HashMap::from([(UserId::new(3).unwrap(), v)])
    );
    assert!(t.apply(&d(DeltaKind::ChannelRemoved { channel: v })));
    assert!(t.voice_participants(v).is_empty());
    assert!(t.voice_places().is_empty());
    // Another session's removal does not touch this tree.
    let other = Delta {
        session_id: SessionId::new(2).unwrap(),
        rev: Rev(1),
        kind: DeltaKind::ChannelRemoved { channel: c2 },
    };
    assert!(!t.apply(&other));
    assert!(t.apply(&d(DeltaKind::SessionEnded)));
    assert!(t.groups().is_empty());
    assert_eq!(t.session(), None);
}

/// A step over a plain list goes to the next wanted place that way,
/// around the end, and nowhere when none is wanted.
#[test]
fn a_step_goes_to_the_next_wanted_place() {
    let list = [1, 2, 3, 4].map(|n| ChannelId::new(n).unwrap());
    let at = |n: usize| Some(list[n]);
    let even = |c: ChannelId| c.get() % 2 == 0;
    assert_eq!(step_in(&list, at(0), 1, even), at(1));
    assert_eq!(step_in(&list, at(3), 1, even), at(1), "around the end");
    assert_eq!(step_in(&list, at(0), -1, even), at(3));
    assert_eq!(step_in(&list, at(0), 1, |_| false), None);
    assert_eq!(step_in(&[], at(0), 1, |_| true), None);
}
