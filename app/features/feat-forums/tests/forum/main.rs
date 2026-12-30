//! The forum view over fake posts: what a user sees and presses, and what
//! the app is asked.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

mod blocked;
mod new_post;
mod sample;
mod settings;

use std::sync::Arc;
use std::time::Duration;

use gpui::{Modifiers, ScrollDelta, ScrollWheelEvent, TestAppContext, point, px, size};
use owncord_client::SettingValue;
use owncord_client::settings::registry;
use owncord_client::types::{
    ConnectionState, DeltaKind, ForumSort, ForumTag, MemberRow, PresenceRow, TagId, UserId,
    UserStatus,
};
use owncord_viewmodel::fixtures;
use sample::{Forum, ideas, posts};

fn tag(n: i64) -> TagId {
    TagId::new(n).unwrap()
}

/// Each layout draws every post, and a press on one opens it beside the
/// forum. The layout is kept.
#[gpui::test]
fn every_layout_shows_the_posts_and_opens_one(cx: &mut TestAppContext) {
    let mut f = Forum::open(cx, size(px(1000.), px(700.)));
    assert!(f.seen("forum-columns"), "the list has columns");
    for (button, id) in [
        ("forum-cards", registry::FORUM_CARDS),
        ("forum-reader", registry::FORUM_READER),
        ("forum-feed", registry::FORUM_FEED),
        ("forum-list", registry::FORUM_LIST),
    ] {
        f.click(button);
        assert_eq!(f.store.text(registry::FORUM_LAYOUT), id);
        for post in [70, 71, 72] {
            assert!(f.seen(&format!("forum-post-{post}")), "{button} {post}");
        }
        assert_eq!(f.seen("forum-columns"), button == "forum-list");
        f.click("forum-post-71");
        assert_eq!(f.open_post(), Some(71));
        f.close_post();
    }
    // Two cards or more stand beside each other.
    f.click("forum-cards");
    let (a, b) = (f.bounds("forum-post-70"), f.bounds("forum-post-71"));
    assert_eq!(a.origin.y, b.origin.y);
    assert_eq!(a.size.height, b.size.height);
    assert!(
        (a.size.width - b.size.width).abs() <= px(1.),
        "the same but for rounding"
    );
    f.vcx.simulate_resize(size(px(500.), px(700.)));
    f.settle();
    let (a, b) = (f.bounds("forum-post-70"), f.bounds("forum-post-71"));
    assert!(b.origin.y > a.origin.y, "one per row where two do not fit");
}

/// The order and the filter ask the server again; the archived posts come
/// under their own heading, once the open ones are read.
#[gpui::test]
fn order_and_tags_start_the_list_again(cx: &mut TestAppContext) {
    let mut f = Forum::open(cx, size(px(1000.), px(700.)));
    let asked = f.take_asked();
    assert_eq!(asked.len(), 2);
    assert!(!asked[0].archived && asked[1].archived);
    assert!(f.seen("forum-older") && f.seen("forum-post-60"));

    f.click("forum-tag-1");
    let asked = f.take_asked();
    assert_eq!(asked[0].tags, [tag(1)]);
    assert!(f.seen("forum-post-70") && !f.seen("forum-post-71"));

    f.click("forum-clear");
    assert!(f.take_asked()[0].tags.is_empty());
    assert!(f.seen("forum-post-71") && !f.seen("forum-clear"));

    f.pick_newest();
    assert_eq!(f.take_asked()[0].sort, ForumSort::Created);
    let (first, second) = (f.bounds("forum-post-72"), f.bounds("forum-post-70"));
    assert!(first.origin.y < second.origin.y, "the newest post is first");
}

/// A tag an admin takes away leaves the filter, so the list does not stay
/// empty with nothing to press.
#[gpui::test]
fn a_tag_that_goes_leaves_the_filter(cx: &mut TestAppContext) {
    let mut f = Forum::open(cx, size(px(1000.), px(700.)));
    f.click("forum-tag-1");
    f.take_asked();
    f.set_forum(ideas(&[2, 3]));
    assert!(f.take_asked()[0].tags.is_empty());
    assert!(f.seen("forum-post-71") && !f.seen("forum-tag-1"));
}

/// A page that does not come waits for Retry. A connection that comes back
/// reads the list again, with the posts still on screen.
#[gpui::test]
fn a_lost_page_is_asked_for_again(cx: &mut TestAppContext) {
    let mut f = Forum::closed(cx, size(px(1000.), px(700.)));
    f.answers.borrow_mut().push_back(None);
    f.show();
    assert!(f.seen("forum-failed"));
    assert_eq!(f.take_asked().len(), 1, "it does not ask by itself");
    f.click("forum-retry");
    assert!(f.seen("forum-post-70") && !f.seen("forum-failed"));
    f.take_asked();

    f.connection(&ConnectionState::Reconnecting {
        failures: 1,
        retry_at: std::time::Instant::now(),
        can_retry_now: true,
        why: None,
    });
    assert!(f.take_asked().is_empty());
    f.delay.set(Duration::from_secs(1));
    f.connection(&sample::connected());
    assert_eq!(f.take_asked().len(), 1);
    assert!(f.seen("forum-post-70"), "what shows stays");
}

/// Edge case: the forum is left while its page is on the way. That page
/// does not land in the forum opened next.
#[gpui::test]
fn a_page_never_lands_in_another_forum(cx: &mut TestAppContext) {
    let mut f = Forum::closed(cx, size(px(1000.), px(700.)));
    f.delay.set(Duration::from_secs(1));
    f.show();
    assert_eq!(f.take_asked().len(), 1);
    f.delay.set(Duration::ZERO);
    f.answers
        .borrow_mut()
        .extend([Some(Vec::new()), Some(Vec::new())]);
    f.go(sample::HELP);
    assert!(f.seen("forum-empty"));
    f.vcx.executor().advance_clock(Duration::from_secs(2));
    f.settle();
    assert!(f.seen("forum-empty") && !f.seen("forum-post-70"));
}

/// A new reply brings its post to the top without a read, and a post made
/// meanwhile shows; one that is deleted goes.
#[gpui::test]
fn the_list_follows_what_happens(cx: &mut TestAppContext) {
    let mut f = Forum::open(cx, size(px(1000.), px(700.)));
    f.take_asked();
    let mut now = posts();
    now[2]["last_message_at"] = "2026-12-23T09:59:00Z".into();
    now.push(sample::post(80, "Fresh", 58, &[]));
    now.remove(1);
    f.set_posts(&now);
    let (top, next) = (f.bounds("forum-post-72"), f.bounds("forum-post-80"));
    assert!(top.origin.y < next.origin.y);
    assert!(f.seen("forum-post-70") && !f.seen("forum-post-71"));
    assert!(f.take_asked().is_empty());
}

/// The guidelines are the topic: they open under the bar and stay as they
/// were left. A forum without a topic has no button.
#[gpui::test]
fn the_guidelines_open_and_are_kept(cx: &mut TestAppContext) {
    let mut f = Forum::open(cx, size(px(1000.), px(700.)));
    assert!(f.seen("forum-guidelines-text"), "open until it is closed");
    f.click("forum-guidelines");
    assert!(!f.seen("forum-guidelines-text"));
    assert_eq!(
        f.store.get(registry::FORUM_GUIDELINES),
        Some(SettingValue::Bool(false))
    );
    f.go(sample::HELP);
    assert!(!f.seen("forum-guidelines") && !f.seen("forum-guidelines-text"));
}

/// In a narrow pane the header's buttons and tags go onto more lines, and
/// the posts have no columns.
#[gpui::test]
fn a_narrow_pane_keeps_everything_in_reach(cx: &mut TestAppContext) {
    let mut f = Forum::open(cx, size(px(300.), px(700.)));
    assert!(f.seen("forum-tag-1") && f.seen("forum-tag-5"));
    assert!(!f.seen("forum-columns"));
    let bar = f.bounds("forum-bar");
    for name in [
        "forum-tag-5",
        "forum-sort",
        "forum-cards",
        "forum-feed",
        "forum-new-post",
        "forum-post-70",
    ] {
        assert!(f.bounds(name).right() <= bar.right(), "{name}");
    }
    let at = f.bounds("forum-post-70").center();
    f.vcx.simulate_click(at, Modifiers::none());
    assert_eq!(f.open_post(), Some(70));
}

/// Twenty long tags in a narrow pane scroll among themselves and leave the
/// posts their room.
#[gpui::test]
fn many_tags_leave_the_posts_their_room(cx: &mut TestAppContext) {
    let mut f = Forum::open(cx, size(px(300.), px(700.)));
    let mut board = ideas(&[1]);
    board.tags = (1..=20)
        .map(|n| ForumTag {
            id: tag(n),
            name: format!("A long tag name {n:02}").into(),
            emoji: None,
        })
        .collect();
    f.set_forum(board);
    let tags = f.bounds("forum-tags");
    assert!(tags.size.height <= px(120.), "{tags:?}");
    assert!(f.bounds("forum-post-70").top() < px(600.));
    assert!(f.bounds("forum-tag-20").top() >= tags.bottom());
    f.vcx.simulate_event(ScrollWheelEvent {
        position: tags.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(-2000.))),
        ..Default::default()
    });
    f.settle();
    assert!(f.bounds("forum-tag-20").bottom() <= tags.bottom() + px(1.));
}

/// The members' names are looked up while a forum shows, once for each
/// change of them; not for who comes and goes.
#[gpui::test]
fn the_names_are_looked_up_only_on_a_change(cx: &mut TestAppContext) {
    let mut f = Forum::closed(cx, size(px(1000.), px(700.)));
    let fox = UserId::new(2).unwrap();
    let name = |name| DeltaKind::MemberChanged {
        row: Arc::new(MemberRow::new(fox, "fox").with_display_name(Some(name))),
    };
    let presence = |status| DeltaKind::PresenceChanged {
        user: fox,
        presence: Arc::new(PresenceRow::new(status)),
    };
    f.apply(name("Fox"));
    assert_eq!(f.names_made(), 0, "no forum shows");
    f.show();
    assert_eq!(f.names_made(), 1);
    f.apply(presence(UserStatus::Dnd));
    f.apply(presence(UserStatus::Idle));
    assert_eq!(f.names_made(), 1, "who is present");
    f.apply(name("Fox Cooper"));
    assert_eq!(f.names_made(), 2, "a name");

    f.go(fixtures::GENERAL);
    f.apply(name("Cooper"));
    assert_eq!(f.names_made(), 2, "the forum is left");
    f.show();
    assert_eq!(f.names_made(), 3, "and shows the new name again");
}

/// The posts are one stop for Tab. The keys reach those past the first
/// screen, which are not drawn, and Enter opens one; cards stand beside each
/// other for Left and Right.
#[gpui::test]
fn the_keys_reach_every_post(cx: &mut TestAppContext) {
    let mut f = Forum::open(cx, size(px(1000.), px(700.)));
    let many: Vec<_> = (0..40)
        .map(|n| sample::post(100 + n, "Post", 59 - u32::try_from(n).unwrap(), &[]))
        .collect();
    f.set_posts(&many);
    assert!(f.seen("forum-post-100") && !f.seen("forum-post-139"));
    let reach = |f: &mut Forum| {
        let reached = (0..40).any(|_| {
            f.press("tab end");
            f.seen("forum-post-139")
        });
        assert!(reached, "Tab reaches the posts");
    };
    reach(&mut f);
    f.press("enter");
    let last = f.open_post().unwrap();
    assert!(f.seen(&format!("forum-post-{last}")), "in view");
    f.press("down enter");
    assert_eq!(f.open_post(), Some(last), "the end");
    f.press("up enter");
    assert_ne!(f.open_post(), Some(last));
    f.press("home enter");
    assert_eq!(f.open_post(), Some(100));
    f.press("pagedown enter");
    let page = f.open_post().unwrap();
    assert!(page > 105 && f.seen(&format!("forum-post-{page}")));

    f.click("forum-cards");
    f.press("home");
    reach(&mut f);
    f.press("home right enter");
    assert_eq!(f.open_post(), Some(101));
    f.press("down left enter");
    let below = f.open_post().unwrap();
    let (first, under) = (
        f.bounds("forum-post-100"),
        f.bounds(&format!("forum-post-{below}")),
    );
    assert_eq!(first.origin.x, under.origin.x);
    assert!(first.origin.y < under.origin.y);
}
