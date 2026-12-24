//! Posts of blocked people in the list (UI-190).

use gpui::{TestAppContext, px, size};

use super::sample::{Forum, HELP, IDEAS, posts};

/// The people who wrote the sample's posts: 70 and the archived 60, 71, 72.
const ANN: i64 = 1;
const BOB: i64 = 2;
const CAT: i64 = 3;

/// In every layout the posts are left out and a line under the list counts
/// them. Blocks and unblocks count at once.
#[gpui::test]
fn posts_of_blocked_people_are_left_out(cx: &mut TestAppContext) {
    let mut f = Forum::open(cx, size(px(1000.), px(700.)));
    assert!(!f.seen("left-out"));
    f.block(&[ANN]);
    for layout in ["forum-cards", "forum-reader", "forum-feed", "forum-list"] {
        f.click(layout);
        assert!(!f.seen("forum-post-70") && !f.seen("forum-post-60"));
        assert!(!f.seen("forum-older"), "no heading over nothing");
        let (last, line) = (f.bounds("forum-post-72"), f.bounds("left-out"));
        assert!(line.top() >= last.bottom(), "under the posts in {layout}");
    }
    f.block(&[ANN, BOB, CAT]);
    assert!(f.seen("left-out") && !f.seen("forum-empty"));
    assert!(!f.seen("forum-columns"), "no columns over nothing");
    f.block(&[CAT]);
    assert!(f.seen("forum-post-70") && !f.seen("forum-post-72"));
    f.block(&[]);
    assert!(f.seen("forum-post-72") && !f.seen("left-out"));
}

/// Show brings back everybody blocked then, until another channel opens.
#[gpui::test]
fn show_is_for_the_forum_on_screen(cx: &mut TestAppContext) {
    let mut f = Forum::open(cx, size(px(1000.), px(700.)));
    f.block(&[ANN]);
    f.click("left-out-show");
    assert!(f.seen("forum-post-70") && f.seen("forum-post-60"));
    assert!(!f.seen("left-out"));
    f.block(&[ANN, BOB]);
    assert!(f.seen("forum-post-70") && !f.seen("forum-post-71"));
    assert!(f.seen("left-out"), "a new block after Show");

    f.go(HELP);
    f.go(IDEAS);
    assert!(!f.seen("forum-post-70") && f.seen("left-out"));
    // The same from the keyboard: the line is the last stop.
    f.vcx.simulate_keystrokes("shift-tab");
    let enter = gpui::Keystroke::parse("enter").unwrap();
    f.vcx.simulate_keystrokes("enter");
    f.vcx.simulate_event(gpui::KeyUpEvent { keystroke: enter });
    f.settle();
    assert!(f.seen("forum-post-70") && !f.seen("left-out"));
}

/// A first page of nothing but blocked people: the next one is still read.
#[gpui::test]
fn a_page_of_blocked_people_reads_on(cx: &mut TestAppContext) {
    let mut f = Forum::closed(cx, size(px(1000.), px(700.)));
    f.block(&[ANN]);
    f.more.set(1);
    let mut rest = posts();
    let first = vec![rest.remove(0)];
    rest.truncate(2);
    f.answers.borrow_mut().extend([Some(first), Some(rest)]);
    f.show();
    let asked = f.take_asked();
    assert_eq!(asked[1].before.as_deref(), Some("c"));
    assert!(f.seen("forum-post-71") && f.seen("forum-post-72"));
    assert!(f.seen("left-out") && !f.seen("forum-post-70"));
}
