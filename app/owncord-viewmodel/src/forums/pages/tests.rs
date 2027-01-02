//! Tests of `forum_pages`.

use super::*;

/// A post made as number `id`, with its last reply in minute `at`.
fn post(id: i64, at: u32, archived: bool, tags: &[i64]) -> serde_json::Value {
    serde_json::json!({
        "id": id, "parent_id": 9, "name": "p", "starter_message_id": null,
        "archived": archived, "locked": false, "auto_archive_minutes": 1440,
        "message_count": 1, "created_at": "2026-12-19T10:00:00Z",
        "last_message_at": format!("2026-12-19T11:{at:02}:00Z"),
        "post": { "tag_ids": tags }
    })
}

fn page(posts: &[serde_json::Value], next: &str) -> ThreadPage {
    serde_json::from_value(serde_json::json!({
        "threads": posts, "has_more": !next.is_empty(), "next_before": next
    }))
    .unwrap()
}

fn known(posts: &[serde_json::Value]) -> Vec<Arc<ThreadRow>> {
    (page(posts, "").threads.iter())
        .map(|t| Arc::new(ThreadRow::from_wire(t, None)))
        .collect()
}

fn shown(p: &ForumPages, known: &[Arc<ThreadRow>]) -> (Vec<i64>, Vec<i64>) {
    let ids = |l: &[Arc<ThreadRow>]| l.iter().map(|t| t.id.get()).collect();
    let posts = p.posts(ChannelId::new(9).unwrap(), known);
    (ids(&posts.open), ids(&posts.archived))
}

fn tag(n: i64) -> TagId {
    TagId::new(n).unwrap()
}

#[test]
fn the_list_reaches_as_far_as_its_pages() {
    let all = [
        post(1, 30, false, &[]),
        post(2, 20, false, &[]),
        post(3, 10, false, &[]),
        post(4, 25, true, &[]),
    ];
    let set = known(&all);
    let mut p = ForumPages::new();
    assert_eq!(shown(&p, &set), (vec![], vec![]));
    let first = p.start().unwrap();
    assert_eq!((first.archived, first.limit), (false, Some(25)));
    assert_eq!(p.start(), None, "one read at a time");
    assert!(!p.land(Some(&page(&all[..2], "c"))));
    assert_eq!(shown(&p, &set), (vec![1, 2], vec![]), "3 is on page two");
    assert_eq!(p.foot(), ForumFoot::More);
    assert_eq!(p.start().unwrap().before.as_deref(), Some("c"));
    assert!(p.land(Some(&page(&all[2..3], ""))), "on to the archived");
    assert!(p.start().unwrap().archived);
    assert!(!p.land(Some(&page(&all[3..], ""))));
    assert_eq!(shown(&p, &set), (vec![1, 2, 3], vec![4]));
    assert_eq!((p.foot(), p.start()), (ForumFoot::End, None));
}

/// A live change needs no page: a reply lifts a post into the list, a new
/// post shows, an archived one changes halves.
#[test]
fn live_changes_move_posts_without_a_read() {
    let mut p = ForumPages::new();
    p.start();
    p.land(Some(&page(
        &[post(1, 30, false, &[]), post(2, 20, false, &[])],
        "c",
    )));
    let set = known(&[
        post(1, 30, false, &[]),
        post(2, 20, true, &[]),
        post(3, 40, false, &[]),
        post(4, 5, false, &[]),
    ]);
    assert_eq!(shown(&p, &set), (vec![3, 1], vec![]));
}

/// The server lists a reopened post on top although its last reply is
/// old: it shows at once, and stays when the next page lands.
#[test]
fn a_reopened_post_shows_with_its_page() {
    let all = [
        post(9, 1, false, &[]),
        post(1, 30, false, &[]),
        post(2, 20, false, &[]),
    ];
    let set = known(&all);
    let mut p = ForumPages::new();
    p.start();
    p.land(Some(&page(&all[..2], "c")));
    assert_eq!(shown(&p, &set).0, [1, 9]);
    p.start();
    p.land(Some(&page(&all[2..], "d")));
    assert_eq!(shown(&p, &set).0, [1, 2, 9]);
    // Last on its page, it takes nothing back that showed.
    let mut p = ForumPages::new();
    p.start();
    p.land(Some(&page(&all[..1], "c")));
    p.start();
    p.land(Some(&page(&all[1..2], "d")));
    assert_eq!(shown(&p, &set).0, [1, 2, 9]);
}

/// Edge case: a server that names the same page as the next one is not asked
/// for ever.
#[test]
fn a_cursor_that_stands_still_ends_its_half() {
    let mut p = ForumPages::new();
    for archived in [false, true] {
        let first = p.start().unwrap();
        assert_eq!((first.archived, first.before), (archived, None));
        assert!(!p.land(Some(&page(&[post(2, 20, archived, &[])], "c"))));
        assert_eq!(p.start().unwrap().before.as_deref(), Some("c"));
        let on = p.land(Some(&page(&[post(1, 10, archived, &[])], "c")));
        assert_eq!(on, !archived, "the archived posts follow the open ones");
    }
    assert_eq!((p.foot(), p.start()), (ForumFoot::End, None));
}

#[test]
fn a_failed_page_waits_for_retry() {
    let mut p = ForumPages::new();
    let first = p.start();
    assert!(!p.land(None));
    assert_eq!((p.foot(), p.start()), (ForumFoot::Failed, None));
    assert_eq!(p.retry(), first);
}

#[test]
fn a_refresh_keeps_the_posts_until_its_page_lands() {
    let all = [post(1, 30, false, &[]), post(2, 20, false, &[])];
    let set = known(&all);
    let mut p = ForumPages::new();
    p.start();
    p.land(Some(&page(&all[..1], "c")));
    p.start();
    p.land(Some(&page(&all[1..], "")));
    p.start();
    p.refresh();
    assert_eq!(shown(&p, &set).0, [1, 2]);
    assert_eq!(p.start().unwrap().before, None);
    assert!(!p.land(None));
    assert_eq!(shown(&p, &set).0, [1, 2], "a failed one too");
    p.retry();
    p.land(Some(&page(&all[..1], "c")));
    assert_eq!(shown(&p, &set).0, [1]);
}

#[test]
fn order_and_tags_start_the_list_again() {
    let all = [post(1, 30, false, &[5]), post(2, 20, false, &[6])];
    let set = known(&all);
    let mut p = ForumPages::new();
    p.start();
    p.land(Some(&page(&all, "")));
    assert!(!p.set_sort(ForumSort::Activity));
    assert!(p.set_sort(ForumSort::Created));
    assert_eq!(
        shown(&p, &set).0,
        [0_i64; 0],
        "the old order's reach is no guide"
    );
    p.start();
    p.land(Some(&page(&all, "")));
    assert_eq!(shown(&p, &set).0, [2, 1]);

    assert!(p.toggle_tag(tag(5)));
    assert_eq!(p.start().unwrap().tags, [tag(5)]);
    p.land(Some(&page(&all[..1], "")));
    assert_eq!(shown(&p, &set).0, [1]);
    for n in 10..14 {
        assert!(p.toggle_tag(tag(n)));
    }
    assert!(!p.toggle_tag(tag(14)), "five at most");
    assert!(p.retain_tags(|t| t == tag(5)));
    assert!(!p.retain_tags(|t| t == tag(5)));
    assert!(p.toggle_tag(tag(5)));
    assert!(p.tags().is_empty());
}
