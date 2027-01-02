//! The tags of a forum post in its thread column (UI-95).

use feat_chat::ThreadPanel;
use owncord_client::types::{
    ActionOutcome, ChannelKind, DeltaGroup, DeltaKind, ForumBoard, ForumTag, PostRow, Rev, TagId,
    ThreadAction, WsErrorCode,
};

use super::*;

const IDEAS: i64 = 2;

fn tag(n: i64) -> TagId {
    TagId::new(n).unwrap()
}

/// Channel 2 as a forum with the tags `tags`, for a moderator.
fn forum(models: &Entity<ViewModels>, vcx: &mut VisualTestContext, rev: u64, tags: &[i64]) {
    let board = ForumBoard {
        tags: (tags.iter())
            .map(|n| ForumTag {
                id: tag(*n),
                name: Arc::from(format!("tag {n}")),
                emoji: None,
            })
            .collect(),
        require_tag: true,
        auto_archive_minutes: 1440,
    };
    let channels = fixtures::channels()
        .iter()
        .map(|c| {
            let mut c = (**c).clone();
            c.can_delete_others = Some(true);
            if c.id == ch(IDEAS) {
                c.kind = ChannelKind::Forum;
                c.forum = Some(Arc::new(board.clone()));
            }
            Arc::new(c)
        })
        .collect();
    vcx.update(|_, cx| {
        models.update(cx, |m, cx| {
            let tree = DeltaKind::ChannelTreeChanged { channels };
            m.apply_group(DeltaGroup::new(session(), Rev(rev), vec![tree]), cx);
        });
    });
    vcx.run_until_parked();
}

/// A post shows its tags in the forum's order, without one the forum no
/// longer has. Who manages it changes them all at once; a refusal keeps the
/// picks, and a forum that asks for a tag does not let the last one go.
#[gpui::test]
fn a_posts_tags_show_and_change(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    forum(&models, &mut vcx, 2, &[3, 1, 2]);
    let mut post = map_vote(true);
    post.parent = ch(IDEAS);
    post.starter = None;
    post.post = Some(Arc::new(PostRow {
        tags: [tag(1), tag(3), tag(9)].into(),
        opening: None,
    }));
    thread_delta(&models, &mut vcx, 3, vec![post]);
    vcx.update(|_, cx| {
        let navigator = models.read(cx).navigator.clone();
        navigator.update(cx, |n, cx| {
            assert!(n.open_thread(ch(50)));
            cx.notify();
        });
    });
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("thread-tag-1").is_some());
    assert!(vcx.debug_bounds("thread-tag-2").is_none());
    assert!(vcx.debug_bounds("thread-starter-deleted").is_none());

    let panel = vcx.read_entity(&shell, |s, _| s.thread_panel().clone());
    let open = |vcx: &mut VisualTestContext| {
        let menu = vcx.update(|_, cx| ThreadPanel::menu(&panel, cx));
        pick(vcx, &menu, "Edit tags");
        vcx.run_until_parked();
        assert!(vcx.debug_bounds("post-tags").is_some());
    };
    open(&mut vcx);
    let before = sent.thread_actions.borrow().len();
    // The first tag, 3, has the keyboard.
    super::row_keys::press(&mut vcx, "enter");
    click(&mut vcx, "post-tags-1");
    click(&mut vcx, "post-tags-confirm");
    assert_eq!(sent.thread_actions.borrow().len(), before, "one must stay");
    click(&mut vcx, "post-tags-2");
    let refusal = ActionOutcome::Refused(Some(WsErrorCode::Forbidden));
    sent.thread_outcome.set(Some(refusal));
    click(&mut vcx, "post-tags-confirm");
    assert!(vcx.debug_bounds("post-tags-error").is_some());
    sent.thread_outcome.set(None);
    click(&mut vcx, "post-tags-confirm");
    assert!(vcx.debug_bounds("post-tags").is_none());
    assert!(matches!(
        sent.thread_actions.borrow().last(),
        Some(ThreadAction::Update { tags: Some(tags), name: None, .. }) if *tags == [tag(2)]
    ));

    // Nothing changed: nothing is sent.
    let before = sent.thread_actions.borrow().len();
    open(&mut vcx);
    click(&mut vcx, "post-tags-confirm");
    assert!(vcx.debug_bounds("post-tags").is_none());
    assert_eq!(sent.thread_actions.borrow().len(), before);

    // Edge case: the window is closed before the refusal comes.
    sent.action_wait.set(Duration::from_secs(1));
    let refusal = ActionOutcome::Refused(Some(WsErrorCode::BadRequest));
    sent.thread_outcome.set(Some(refusal));
    open(&mut vcx);
    click(&mut vcx, "post-tags-2");
    click(&mut vcx, "post-tags-confirm");
    vcx.simulate_keystrokes("escape");
    assert!(vcx.debug_bounds("post-tags").is_none());
    assert!(toast_texts(&mut vcx).is_empty());
    vcx.executor().advance_clock(Duration::from_secs(1));
    vcx.run_until_parked();
    assert_eq!(toast_texts(&mut vcx).len(), 1);
}
