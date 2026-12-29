//! New Post over fake posts: what the user writes, what is asked of the
//! server, and what its answers do.

use gpui::{TestAppContext, px, size};
use owncord_client::types::{ChannelId, PostOutcome, WsErrorCode};
use owncord_client::uploads::PostFiles;
use owncord_ui::toast;

use super::sample::{Forum, GENERAL, HELP, IDEAS, ideas};
use super::tag;

fn opened(cx: &mut TestAppContext) -> Forum {
    let mut f = Forum::open(cx, size(px(1000.), px(700.)));
    f.click("forum-new-post");
    assert!(f.seen("new-post") && f.seen("new-post-guidelines"));
    f
}

fn created(post: i64, skipped: &[&str]) -> PostOutcome {
    PostOutcome::Created {
        post: ChannelId::new(post),
        skipped: skipped.iter().map(|s| (*s).to_owned()).collect(),
    }
}

/// The title has the focus. What is written goes to the forum, and the post
/// opens beside it.
#[gpui::test]
fn a_post_is_written_and_opens(cx: &mut TestAppContext) {
    let mut f = opened(cx);
    f.vcx.simulate_input("Chairs");
    f.click("new-post-tag-3");
    f.click("new-post-tag-1");
    f.click("new-post-message");
    f.vcx.simulate_input("Who brings some?");
    f.click("new-post-submit");
    let sent = f.sent();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].channel.get(), IDEAS);
    assert_eq!(sent[0].title, "Chairs");
    assert_eq!(sent[0].content, "Who brings some?");
    assert_eq!(sent[0].tags, [tag(1), tag(3)], "in the forum's order");

    // Nothing closes the window while the post is on its way.
    f.vcx.simulate_keystrokes("escape");
    f.click("new-post-cancel");
    assert!(f.seen("new-post"));
    f.answer(created(70, &[]));
    assert!(!f.seen("new-post"));
    assert_eq!(f.open_post(), Some(70));
    assert_eq!(f.ended(), [(true, 0)]);
}

/// What is missing is said in place, and nothing goes out.
#[gpui::test]
fn what_is_missing_is_said(cx: &mut TestAppContext) {
    let mut f = Forum::open(cx, size(px(1000.), px(700.)));
    let mut board = ideas(&[1, 2]);
    board.require_tag = true;
    f.set_forum(board);
    f.click("forum-new-post");
    f.click("new-post-submit");
    assert_eq!(f.error(), "Give your post a title.");
    f.vcx.simulate_input("Chairs");
    f.settle();
    assert_eq!(f.error(), "", "writing it takes the line away");
    f.vcx.simulate_keystrokes("enter");
    assert_eq!(f.error(), "Pick at least one tag.");
    f.press("space");
    assert_eq!(f.error(), "", "the keyboard is on the first tag");
    f.click("new-post-tag-1");
    f.click("new-post-tag-2");
    f.click("new-post-submit");
    assert_eq!(f.error(), "Write a message or attach a file.");
    f.files(PostFiles::Uploading);
    f.click("new-post-submit");
    assert_eq!(f.error(), "Wait for the uploads to finish.");
    f.files(PostFiles::Failed);
    f.click("new-post-submit");
    assert_eq!(f.error(), "Remove the file that failed, or try it again.");
    assert!(f.sent().is_empty());

    f.files(PostFiles::Ready(vec!["up-1".into()]));
    f.click("new-post-submit");
    assert_eq!(f.sent()[0].files, ["up-1"], "files alone are enough");
}

/// Edge case: no answer comes. The post is kept, sending it again names the
/// same files, and an answer that comes late still ends the window.
#[gpui::test]
fn a_post_without_an_answer_can_go_again(cx: &mut TestAppContext) {
    let mut f = opened(cx);
    f.vcx.simulate_input("Chairs");
    f.files(PostFiles::Ready(vec!["up-1".into()]));
    f.click("new-post-submit");
    assert_eq!(f.asked_again(), [false]);
    f.answer(PostOutcome::Unconfirmed);
    assert!(f.error().starts_with("No answer from the server"));
    f.click("new-post-submit");
    assert_eq!(f.asked_again(), [true]);
    let sent = f.sent();
    assert_eq!(sent[0], sent[1]);
    // The first request is answered after all.
    f.answer_to(0, created(71, &["up-1"]));
    assert!(!f.seen("new-post"));
    assert_eq!(f.open_post(), Some(71));
    assert_eq!(f.ended(), [(true, 1)], "the file left out is withdrawn");
    let shown = f.vcx.update(|_, cx| toast::shown(cx));
    assert!(shown.iter().any(|t| t.message.starts_with("Posted, but 1")));
}

/// A refusal keeps what was written.
#[gpui::test]
fn a_refusal_shows_and_the_post_is_kept(cx: &mut TestAppContext) {
    let mut f = opened(cx);
    f.vcx.simulate_input("Chairs");
    f.click("new-post-message");
    f.vcx.simulate_input("Some");
    for (code, says) in [
        (WsErrorCode::Forbidden, "You can't post in this forum."),
        (WsErrorCode::RateLimited, "You're posting too fast"),
        (
            WsErrorCode::Internal,
            "Couldn't create the post. Your text is still here. Try again.",
        ),
    ] {
        f.click("new-post-submit");
        f.answer(PostOutcome::Refused {
            code: Some(code),
            retry_after: None,
        });
        assert!(f.error().starts_with(says), "{}", f.error());
    }
    f.offline.set(true);
    f.click("new-post-submit");
    assert!(f.error().starts_with("Not connected"));
    assert!(
        f.sent()
            .iter()
            .all(|p| p.title == "Chairs" && p.content == "Some")
    );
}

/// A stray click beside the window keeps it; Escape, Cancel and leaving the
/// forum close it, and the files of the post go.
#[gpui::test]
fn closing_it_drops_the_files(cx: &mut TestAppContext) {
    let mut f = opened(cx);
    f.click_beside();
    assert!(f.seen("new-post"));
    f.vcx.simulate_keystrokes("escape");
    f.settle();
    assert!(!f.seen("new-post"));
    assert_eq!(f.ended(), [(false, 0)]);

    f.click("forum-new-post");
    f.click("new-post-cancel");
    assert!(!f.seen("new-post"));
    assert_eq!(f.ended(), [(false, 0)]);

    f.click("forum-new-post");
    f.go(HELP);
    assert!(!f.seen("new-post"));
    assert_eq!(f.ended(), [(false, 0)]);
}

/// A click on a notification shows another channel: the window stays with
/// what was written, and the post goes to its own forum. The channel shown
/// since stays on screen.
#[gpui::test]
fn another_channel_keeps_what_was_written(cx: &mut TestAppContext) {
    let mut f = opened(cx);
    f.vcx.simulate_input("Chairs");
    f.click("new-post-tag-3");
    f.click("new-post-message");
    f.vcx.simulate_input("Some");
    f.go(HELP);
    assert!(f.seen("new-post") && f.seen("new-post-guidelines"));
    f.click("new-post-submit");
    let sent = f.sent();
    assert_eq!((sent[0].channel.get(), &*sent[0].title), (IDEAS, "Chairs"));
    assert_eq!(sent[0].tags, [tag(3)]);

    // It sends while yet another one is shown, and the refusal is seen.
    f.go(GENERAL);
    assert!(f.seen("new-post"));
    f.answer(PostOutcome::Refused {
        code: Some(WsErrorCode::RateLimited),
        retry_after: None,
    });
    assert!(f.error().starts_with("You're posting too fast"));
    f.click("new-post-submit");
    f.answer(created(70, &[]));
    assert!(!f.seen("new-post"));
    assert_eq!(f.open_post(), None);
}

/// Another server on screen keeps the window as well: it still knows the
/// forum's tags. It goes with its session.
#[gpui::test]
fn another_server_keeps_what_was_written(cx: &mut TestAppContext) {
    let mut f = opened(cx);
    f.vcx.simulate_input("Chairs");
    f.click("new-post-tag-1");
    f.show_other_server();
    assert!(f.seen("new-post") && f.seen("new-post-tag-1"));
    f.files(PostFiles::Ready(vec!["up-1".into()]));
    f.click("new-post-submit");
    assert_eq!(f.sent()[0].tags, [tag(1)]);
    f.answer(PostOutcome::NotSent);
    f.end_session();
    assert!(!f.seen("new-post"));
}

/// Who may not write in the forum gets no button and no hint of one.
#[gpui::test]
fn there_is_no_button_for_who_may_not_post(cx: &mut TestAppContext) {
    let mut f = Forum::open(cx, size(px(1000.), px(700.)));
    f.may_post(false);
    assert!(!f.seen("forum-new-post"));
    f.answers.borrow_mut().extend([Some(vec![]), Some(vec![])]);
    f.go(HELP);
    assert!(f.seen("forum-empty") && !f.seen("forum-empty-hint"));
    f.may_post(true);
    assert!(f.seen("forum-new-post") && f.seen("forum-empty-hint"));
}

/// Losing the right to attach files while the post is written names the
/// files, not the forum: without them the post goes.
#[gpui::test]
fn a_post_with_files_says_when_none_may_go(cx: &mut TestAppContext) {
    let mut f = opened(cx);
    f.vcx.simulate_input("Chairs");
    f.click("new-post-message");
    f.vcx.simulate_input("Who brings some?");
    f.files(PostFiles::Ready(vec!["up-1".into()]));
    f.may_attach(false);
    f.click("new-post-submit");
    assert_eq!(f.error(), "You can't attach files in this channel.");
    assert!(f.sent().is_empty());
    f.files(PostFiles::Ready(vec![]));
    f.click("new-post-submit");
    assert_eq!(f.sent().len(), 1);
}

/// The window goes to the tray while a post is written: New Post has it
/// again, and its files are still there. Cancel drops it for good.
#[gpui::test]
fn the_tray_keeps_what_was_written(cx: &mut TestAppContext) {
    let mut f = opened(cx);
    f.vcx.simulate_input("Chairs");
    f.click("new-post-tag-3");
    f.click("new-post-message");
    f.vcx.simulate_input("Some");
    f.through_the_tray(|_| {});
    assert!(!f.seen("new-post"));
    assert_eq!(f.ended(), [], "the files stay");
    f.click("forum-new-post");
    f.offline.set(true);
    f.click("new-post-submit");
    f.offline.set(false);
    f.through_the_tray(|_| {});
    f.click("forum-new-post");
    f.click("new-post-submit");
    let sent = f.sent();
    assert_eq!((&*sent[0].title, &*sent[0].content), ("Chairs", "Some"));
    assert_eq!(sent[0].tags, [tag(3)]);
    f.answer(PostOutcome::NotSent);
    f.click("new-post-cancel");
    assert_eq!(f.ended(), [(false, 0)]);
    f.click("forum-new-post");
    f.click("new-post-submit");
    assert_eq!(f.error(), "Give your post a title.");

    // Nothing written: nothing to keep.
    f.through_the_tray(|_| {});
    assert_eq!(f.ended(), [(false, 0)]);
}

/// Edge case: the post is on its way when the window goes, and its answer
/// comes while there is none.
#[gpui::test]
fn an_answer_that_came_in_the_tray_counts(cx: &mut TestAppContext) {
    let mut f = opened(cx);
    f.vcx.simulate_input("Chairs");
    f.files(PostFiles::Ready(vec!["up-1".into()]));
    f.click("new-post-submit");
    f.through_the_tray(|f| {
        f.answer(PostOutcome::Refused {
            code: Some(WsErrorCode::Forbidden),
            retry_after: None,
        });
    });
    f.click("forum-new-post");
    assert_eq!(f.error(), "You can't post in this forum.");

    // Still waiting when the window is back: the answer ends New Post.
    f.click("new-post-submit");
    f.through_the_tray(|_| {});
    f.click("forum-new-post");
    f.click("new-post-cancel");
    assert!(f.seen("new-post"), "it is on its way");
    f.answer(created(70, &[]));
    assert!(!f.seen("new-post"));
    assert_eq!(f.open_post(), Some(70));
    assert_eq!(f.ended(), [(true, 0)]);

    // Made in the meantime: the next New Post is an empty one.
    f.close_post();
    f.click("forum-new-post");
    f.vcx.simulate_input("Tables");
    f.click("new-post-submit");
    f.through_the_tray(|f| f.answer(created(71, &["up-1"])));
    assert_eq!(f.ended(), []);
    f.click("forum-new-post");
    assert_eq!(f.ended(), [(true, 1)], "the file left out is withdrawn");
    f.click("new-post-submit");
    assert_eq!(f.error(), "Give your post a title.");
}

/// Edge case: the forum goes while the post waits.
#[gpui::test]
fn a_session_that_ends_takes_the_kept_post(cx: &mut TestAppContext) {
    let mut f = opened(cx);
    f.vcx.simulate_input("Chairs");
    f.through_the_tray(Forum::end_session);
    let models = f.models.clone();
    let at = owncord_viewmodel::DraftKey {
        session: super::sample::session(),
        channel: ChannelId::new(IDEAS).unwrap(),
    };
    let kept = f.vcx.update(|_, cx| {
        let drafts = models.read(cx).drafts.clone();
        drafts.update(cx, |d, _| d.take_post(at))
    });
    assert!(kept.is_none());
}
