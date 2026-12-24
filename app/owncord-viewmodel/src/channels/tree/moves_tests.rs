use owncord_client::types::{
    CategoryId, ChannelCategory, ChannelId, ChannelKind, ChannelPlace, ChannelRow, Delta,
    DeltaKind, Rev, SessionId,
};
use std::sync::Arc;

use super::tests::row;
use super::{ChannelSpot, ChannelTree, GroupKey};
use crate::channels::sidebar_pins::SidebarPins;

const A: Option<(i64, &str, i64)> = Some((4, "A", 0));
const B: Option<(i64, &str, i64)> = Some((5, "B", 1));

fn ch(id: i64) -> ChannelId {
    ChannelId::new(id).unwrap()
}

pub(super) fn cat(id: i64) -> CategoryId {
    CategoryId::new(id).unwrap()
}

fn feed(t: &mut ChannelTree, kind: DeltaKind) {
    t.apply(&Delta {
        session_id: SessionId::new(1).unwrap(),
        rev: Rev(1),
        kind,
    });
}

fn channels(t: &mut ChannelTree, rows: Vec<Arc<ChannelRow>>) {
    let channels = Arc::from(rows);
    feed(t, DeltaKind::ChannelTreeChanged { channels });
}

fn rows() -> Vec<Arc<ChannelRow>> {
    use ChannelKind::{Text, Voice};
    vec![
        row(1, "loose", Text, None, 0),
        row(2, "a1", Text, A, 3),
        row(3, "a2", Text, A, 3),
        row(4, "a3", Text, A, 9),
        row(5, "talk", Voice, A, 1),
        row(6, "b1", Text, B, 5),
        row(7, "lounge", Voice, None, 2),
    ]
}

pub(super) fn tree() -> ChannelTree {
    let mut t = ChannelTree::new();
    channels(&mut t, rows());
    t
}

/// The ids under each category, the loose ones first.
fn shown(t: &ChannelTree) -> Vec<Vec<i64>> {
    let ids = |g: &super::ChannelGroup| g.channels.iter().map(|c| c.id.get()).collect();
    t.groups().iter().map(ids).collect()
}

/// (channel, position) of each change.
fn places(places: Option<Vec<ChannelPlace>>) -> Option<Vec<(i64, i64)>> {
    Some(
        (places?.iter())
            .map(|p| (p.channel.get(), p.position))
            .collect(),
    )
}

fn at(group: GroupKey, row: i64, before: bool) -> ChannelSpot {
    ChannelSpot {
        group,
        row: Some((ch(row), before)),
    }
}

/// Up and down swap with the neighbour of the same kind on the group's own
/// positions, and equal ones go apart.
#[test]
fn a_step_swaps_with_its_own_kind() {
    let (t, none) = (tree(), &SidebarPins::new());
    let step = |id, down| places(t.channel_step(ch(id), down, none, |_| false));
    assert_eq!(step(2, false), None);
    assert_eq!(step(2, true), Some(vec![(2, 4)]));
    assert_eq!(step(3, true), Some(vec![(4, 4), (3, 9)]));
    assert_eq!(step(4, true), None, "a voice channel is next");
    assert_eq!(step(5, false), None);
    assert_eq!(step(99, true), None);
    // Channel 3 is hidden: the next one on screen is 4.
    let past = places(t.channel_step(ch(2), true, none, |c| c == ch(3)));
    assert_eq!(past, Some(vec![(4, 3), (2, 9)]));
}

/// A drop in the channel's own group, in another one, and where it cannot
/// go.
#[test]
fn a_drop_takes_a_place_or_is_refused() {
    let (t, none) = (tree(), &SidebarPins::new());
    let (a, b) = (GroupKey::Category(cat(4)), GroupKey::Category(cat(5)));
    let drop = |id, spot: ChannelSpot| t.channel_drop(ch(id), &spot, none);
    let own = |id, row, before| places(drop(id, at(a.clone(), row, before)));
    // The slots of the group are 1, 3, 4 and 9.
    assert_eq!(own(4, 2, true), Some(vec![(4, 1), (3, 4), (5, 9)]));
    assert_eq!(own(2, 2, true), Some(vec![]), "on itself");
    assert_eq!(own(2, 5, true), None, "text under voice");

    let into = drop(2, at(b.clone(), 6, true)).unwrap();
    let filed = ChannelPlace {
        channel: ch(2),
        position: 5,
        category: ChannelCategory::Is(cat(5)),
    };
    assert_eq!(into[0], filed);
    assert_eq!((into[1].channel, into[1].position), (ch(6), 6));
    let header = |group| ChannelSpot { group, row: None };
    assert_eq!(places(drop(5, header(b.clone()))), Some(vec![(5, 6)]));
    let empty = GroupKey::Category(cat(8));
    assert_eq!(places(drop(2, header(empty))), Some(vec![(2, 10)]));
    let loose = drop(5, header(GroupKey::Uncategorized)).unwrap();
    assert_eq!(loose[0].category, ChannelCategory::None);

    assert_eq!(drop(2, header(GroupKey::VoiceFallback)), None);
    assert_eq!(drop(2, header(GroupKey::Pinned)), None);
    assert_eq!(drop(2, header(GroupKey::Named("Old".into()))), None);
}

/// A move shows at once. It ends when the server confirms it, says
/// something else, or refuses it.
#[test]
fn a_move_shows_before_the_server_has_it() {
    let (mut t, none) = (tree(), &SidebarPins::new());
    let start = shown(&t);
    let first = t.channel_step(ch(2), true, none, |_| false).unwrap();
    let by = t.show_moved(&first);
    assert_eq!(shown(&t)[2], [3, 2, 4, 5]);
    assert!(t.end_moved(by), "refused");
    assert_eq!(shown(&t), start);

    // Two quick moves: the answer to the first does not undo the second.
    let first_by = t.show_moved(&first);
    let second = t.channel_step(ch(2), true, none, |_| false).unwrap();
    let second_by = t.show_moved(&second);
    assert_eq!(shown(&t)[2], [3, 4, 2, 5]);
    let mut now = rows();
    now[1] = row(2, "a1", ChannelKind::Text, A, 4);
    channels(&mut t, now.clone());
    t.end_moved(first_by);
    assert_eq!(shown(&t)[2], [3, 4, 2, 5]);

    // Somebody else moves the same channel: that counts.
    now[1] = row(2, "a1", ChannelKind::Text, B, 0);
    channels(&mut t, now);
    let after = shown(&t);
    assert!(after[3].contains(&2), "{after:?}");
    t.end_moved(second_by);
    assert!(shown(&t)[3].contains(&2));
}

/// A channel moved to another category is in it at once.
#[test]
fn another_category_shows_at_once() {
    let (mut t, none) = (tree(), &SidebarPins::new());
    let spot = at(GroupKey::Category(cat(5)), 6, true);
    let to = t.channel_drop(ch(2), &spot, none).unwrap();
    t.show_moved(&to);
    assert_eq!(shown(&t)[3], [2, 6]);
    let row = &t.groups()[3].channels[0];
    assert_eq!(row.category.as_deref(), Some("B"));
}

/// Edge case: positions at the top of what there is. The group starts again
/// at 0.
#[test]
fn a_channel_moves_below_the_highest_position() {
    let top = |id, category| row(id, "top", ChannelKind::Text, category, i64::MAX);
    let mut t = ChannelTree::new();
    channels(
        &mut t,
        vec![
            row(1, "loose", ChannelKind::Text, None, 0),
            top(2, A),
            top(3, A),
        ],
    );
    let step = places(t.channel_step(ch(2), true, &SidebarPins::new(), |_| false));
    assert_eq!(step, Some(vec![(3, 0), (2, 1)]));
    let into = at(GroupKey::Category(cat(4)), 2, true);
    let drop = places(t.channel_drop(ch(1), &into, &SidebarPins::new()));
    assert_eq!(drop, Some(vec![(1, 0), (2, 1), (3, 2)]));
}
