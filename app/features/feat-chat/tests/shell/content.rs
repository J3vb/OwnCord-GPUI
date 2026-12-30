//! Content in place of the chat: a forum channel shows the view another
//! feature draws, and no chat is open under it. The view is a plain box here.

use feat_chat::ContentParts;
use gpui::{AnyView, Render};
use owncord_client::types::{
    ChannelKind, ChannelRow, DeltaGroup, DeltaKind, MemberTimeout, MessageRow, Rev, UserId,
};
use owncord_viewmodel::{ForumChoices, ForumLayout, MainContent};

use super::*;

const IDEAS: i64 = 2;

pub(super) struct Posts;

impl Render for Posts {
    fn render(
        &mut self,
        _: &mut gpui::Window,
        _: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        use gpui::{InteractiveElement as _, Styled as _};
        gpui::div()
            .size_full()
            .debug_selector(|| "the-posts".into())
    }
}

fn apply(models: &Entity<ViewModels>, vcx: &mut VisualTestContext, rev: u64, kind: DeltaKind) {
    vcx.update(|_, cx| {
        models.update(cx, |m, cx| {
            m.apply_group(DeltaGroup::new(session(), Rev(rev), vec![kind]), cx);
        });
    });
    vcx.run_until_parked();
}

/// The sample's tree, with channel 2 as a forum.
pub(super) fn with_forum() -> DeltaKind {
    let channels = fixtures::channels()
        .iter()
        .map(|c| {
            let mut c = (**c).clone();
            if c.id == ch(IDEAS) {
                c.kind = ChannelKind::Forum;
                c.topic = Some(Arc::from("One idea per post"));
            }
            Arc::new(c)
        })
        .collect();
    DeltaKind::ChannelTreeChanged { channels }
}

pub(super) fn draw_posts(shell: &Entity<ServerShell>, vcx: &mut VisualTestContext) {
    vcx.update(|w, cx| {
        let parts = ContentParts::default().with(
            MainContent::Forum,
            Rc::new(|_, _, cx| AnyView::from(cx.new(|_| Posts))),
        );
        shell.update(cx, |s, cx| s.set_content(parts, w, cx));
    });
    vcx.run_until_parked();
}

/// What the app does with every step of the navigator.
fn step(models: &Entity<ViewModels>, vcx: &mut VisualTestContext) {
    vcx.update(|_, cx| models.update(cx, |m, cx| m.refresh_chat_shown(cx)));
    vcx.run_until_parked();
}

/// A forum and the Moderation Center take the width of the member list; its
/// button shows the list for the moment, and a chat has it back.
#[gpui::test]
fn the_members_make_room_for_what_takes_the_chat(cx: &mut TestAppContext) {
    let (shell, _, mut vcx, models) = open_with_models(cx, size(px(1400.), px(800.)));
    apply(&models, &mut vcx, 2, with_forum());
    draw_posts(&shell, &mut vcx);
    assert!(vcx.debug_bounds("member-list").is_some());

    select(&shell, &mut vcx, IDEAS);
    step(&models, &mut vcx);
    assert!(vcx.debug_bounds("member-list").is_none());
    click(&mut vcx, "toggle-members");
    assert!(vcx.debug_bounds("member-list").is_some());

    select(&shell, &mut vcx, 1);
    step(&models, &mut vcx);
    assert!(vcx.debug_bounds("member-list").is_some());

    vcx.update(|_, cx| {
        let navigator = models.read(cx).navigator.clone();
        navigator.update(cx, |n, cx| {
            n.toggle_moderation();
            cx.notify();
        });
    });
    step(&models, &mut vcx);
    assert!(vcx.debug_bounds("member-list").is_none());
}

fn select(shell: &Entity<ServerShell>, vcx: &mut VisualTestContext, channel: i64) {
    vcx.update(|_, cx| shell.update(cx, |s, cx| s.select_channel(ch(channel), cx)));
    vcx.run_until_parked();
}

/// A post beside the forum and a direct message over it have rows too, with
/// no chat in the main pane: their messages are forwarded and reported.
#[gpui::test]
fn a_message_beside_a_forum_is_forwarded_and_reported(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(900.)));
    apply(&models, &mut vcx, 2, with_forum());
    draw_posts(&shell, &mut vcx);
    select(&shell, &mut vcx, IDEAS);
    assert_eq!(open_channel(&shell, &mut vcx), None);
    let menu = message_menu(&shell, &mut vcx, 3);
    pick(&mut vcx, &menu, "Report Message");
    assert_eq!(sent.server_calls.borrow().len(), 1);
    pick(&mut vcx, &menu, "Forward");
    assert!(vcx.debug_bounds("forward").is_some());
}

/// The forum's view stands under the channel's name, without the message
/// box; what was being written elsewhere waits there, and nothing typed on
/// the forum lands in it.
#[gpui::test]
fn a_forum_takes_the_place_of_the_chat(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    apply(&models, &mut vcx, 2, with_forum());
    draw_posts(&shell, &mut vcx);
    assert_eq!(open_channel(&shell, &mut vcx), Some(ch(1)));
    vcx.simulate_input("half");

    select(&shell, &mut vcx, IDEAS);
    assert!(vcx.debug_bounds("the-posts").is_some());
    assert!(vcx.debug_bounds("main-title").is_some());
    assert!(vcx.debug_bounds("composer").is_none());
    assert!(vcx.debug_bounds("channel-topic").is_some());
    assert!(vcx.debug_bounds("toggle-pins").is_none());
    assert_eq!(open_channel(&shell, &mut vcx), None);
    let panes = vcx.read_entity(&models, |m, cx| m.navigator.read(cx).visible_panes());
    assert_eq!(panes.main_channel, Some(ch(IDEAS)), "the server is told");
    assert!(!panes.main_at_bottom, "no messages are read");
    vcx.simulate_input("x");
    vcx.simulate_keystrokes("enter");
    assert!(sent.sends.borrow().is_empty());

    vcx.simulate_keystrokes("alt-up");
    assert!(vcx.debug_bounds("the-posts").is_none());
    assert_eq!(open_channel(&shell, &mut vcx), Some(ch(1)));
    assert_eq!(composer_text(&shell, &mut vcx), "half");
    vcx.simulate_keystrokes("enter");
    assert_eq!(
        sent.sends.borrow().last().cloned(),
        Some((session(), ch(1), "half".to_owned()))
    );
}

/// The channel is on screen before the tree says it is a forum (the start of
/// a session), and a forum nobody draws stays a chat.
#[gpui::test]
fn a_channel_that_turns_out_to_be_a_forum_becomes_one(cx: &mut TestAppContext) {
    let (shell, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    select(&shell, &mut vcx, IDEAS);
    apply(&models, &mut vcx, 2, with_forum());
    assert_eq!(open_channel(&shell, &mut vcx), Some(ch(IDEAS)));

    draw_posts(&shell, &mut vcx);
    assert!(vcx.debug_bounds("the-posts").is_some());
    assert_eq!(open_channel(&shell, &mut vcx), None);

    let channels = fixtures::channels();
    apply(
        &models,
        &mut vcx,
        3,
        DeltaKind::ChannelTreeChanged { channels },
    );
    assert!(vcx.debug_bounds("the-posts").is_none());
    assert_eq!(open_channel(&shell, &mut vcx), Some(ch(IDEAS)));
    apply(&models, &mut vcx, 4, with_forum());
    assert!(vcx.debug_bounds("the-posts").is_some());
}

/// A post open beside its forum, with the messages `rows`.
fn post_beside_its_forum(
    cx: &mut TestAppContext,
    rows: Arc<[Arc<MessageRow>]>,
) -> (
    Entity<ServerShell>,
    Rc<Sent>,
    VisualTestContext,
    Entity<ViewModels>,
) {
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    apply(&models, &mut vcx, 2, with_forum());
    draw_posts(&shell, &mut vcx);
    select(&shell, &mut vcx, IDEAS);
    let mut post = map_vote(true);
    post.parent = ch(IDEAS);
    thread_delta(&models, &mut vcx, 3, vec![post]);
    vcx.update(|_, cx| {
        let navigator = models.read(cx).navigator.clone();
        navigator.update(cx, |n, cx| {
            assert!(n.open_thread(ch(50)));
            cx.notify();
        });
    });
    vcx.run_until_parked();
    assert_eq!(thread_shown(&shell, &mut vcx), Some(ch(50)));
    assert!(vcx.debug_bounds("the-posts").is_some());
    let snapshot = DeltaKind::WindowSnapshot {
        window: WindowKey(ch(50)),
        rev: Rev(4),
        rows,
        stale: false,
    };
    apply(&models, &mut vcx, 4, snapshot);
    (shell, sent, vcx, models)
}

/// A post opens beside its forum, and its messages take the same actions as
/// in any thread although no chat is open.
#[gpui::test]
fn a_post_beside_its_forum_works_as_a_thread(cx: &mut TestAppContext) {
    let rows = fixtures::messages(50, 2);
    let own = Arc::clone(&rows[0]);
    let (shell, sent, mut vcx, _) = post_beside_its_forum(cx, rows);
    let weak = shell.downgrade();
    let menu = vcx.read_entity(&shell, |s, cx| s.message_menu(&weak, &own, cx));
    assert!(has(&menu, "Reply"));
    assert!(!has(&menu, "Create Thread"));
    vcx.update(|_, cx| {
        shell.update(cx, |s, cx| {
            s.set_pinned(ch(50), own.server_id().unwrap(), true, cx);
        });
    });
    assert_eq!(sent.actions.borrow().len(), 1);
}

/// The viewer's timeout ends while no chat is open that waits for it: the
/// post's messages take reactions again.
#[expect(
    clippy::disallowed_methods,
    reason = "a timeout ends on the real clock"
)]
#[gpui::test]
fn a_post_beside_its_forum_sees_a_timeout_end(cx: &mut TestAppContext) {
    let (shell, _, mut vcx, models) = post_beside_its_forum(cx, fixtures::messages(50, 2));
    let DeltaKind::ChannelTreeChanged { channels } = with_forum() else {
        panic!("no channels");
    };
    let locked = |c: &Arc<ChannelRow>| {
        let mut c = (**c).clone();
        c.can_send = Some(false);
        Arc::new(c)
    };
    let channels = channels.iter().map(locked).collect();
    apply(
        &models,
        &mut vcx,
        5,
        DeltaKind::ChannelTreeChanged { channels },
    );
    let lasts = std::time::Duration::from_millis(1_500);
    let until = owncord_viewmodel::now_unix_ms() + 1_500;
    let timeouts = Arc::from([MemberTimeout::new(UserId::new(1).unwrap(), until)]);
    apply(
        &models,
        &mut vcx,
        6,
        DeltaKind::TimeoutsChanged { timeouts },
    );
    let list = vcx.read_entity(&shell, |s, cx| {
        s.thread_panel().read(cx).list().unwrap().clone()
    });
    let before = vcx.read_entity(&list, |l, _| l.draws());
    std::thread::sleep(lasts);
    vcx.executor().advance_clock(lasts);
    vcx.run_until_parked();
    assert!(vcx.read_entity(&list, |l, _| l.draws()) > before);
}

/// The question before an age-restricted channel comes before a forum's
/// posts too, and the line that takes the answer back stands above them.
#[gpui::test]
fn the_age_question_comes_before_the_posts(cx: &mut TestAppContext) {
    let (shell, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    draw_posts(&shell, &mut vcx);
    for (rev, agreed) in [(2, false), (3, true), (4, false)] {
        let DeltaKind::ChannelTreeChanged { channels } = with_forum() else {
            panic!()
        };
        let channels = (channels.iter())
            .map(|c| {
                let mut c = (**c).clone();
                (c.nsfw, c.nsfw_acknowledged) = (c.id == ch(IDEAS), agreed);
                Arc::new(c)
            })
            .collect();
        apply(
            &models,
            &mut vcx,
            rev,
            DeltaKind::ChannelTreeChanged { channels },
        );
        select(&shell, &mut vcx, IDEAS);
        let mut shown = |name| vcx.debug_bounds(name).is_some();
        assert_eq!(shown("age-gate"), !agreed);
        assert_eq!((shown("the-posts"), shown("age-bar")), (agreed, agreed));
        assert!(!shown("composer"));
    }
}

/// In the reader the open post gets the room and the forum a list's width;
/// in the other layouts, and in a text channel, the thread keeps its own.
#[gpui::test]
fn the_reader_gives_the_open_post_the_room(cx: &mut TestAppContext) {
    let (shell, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    apply(&models, &mut vcx, 2, with_forum());
    draw_posts(&shell, &mut vcx);
    select(&shell, &mut vcx, IDEAS);
    let widths = |vcx: &mut VisualTestContext| {
        vcx.run_until_parked();
        let of = |vcx: &mut VisualTestContext, id| vcx.debug_bounds(id).map(|b| b.size.width);
        (of(vcx, "the-posts"), of(vcx, "thread-panel"))
    };
    let choose = |vcx: &mut VisualTestContext, layout| {
        vcx.update(|_, cx| {
            let choices = ForumChoices {
                layout,
                ..ForumChoices::default()
            };
            models.update(cx, |m, cx| m.set_forum_choices(choices, cx));
        });
    };
    choose(&mut vcx, ForumLayout::Reader);
    let (alone, _) = widths(&mut vcx);

    let mut post = map_vote(true);
    post.parent = ch(IDEAS);
    thread_delta(&models, &mut vcx, 3, vec![post]);
    vcx.update(|_, cx| {
        let navigator = models.read(cx).navigator.clone();
        navigator.update(cx, |n, cx| {
            assert!(n.open_thread(ch(50)));
            cx.notify();
        });
    });
    let (list, post) = widths(&mut vcx);
    assert!(list < alone, "no post open: the list has the pane");
    assert!(post > list);
    assert!(vcx.debug_bounds("thread-resize").is_none());

    choose(&mut vcx, ForumLayout::List);
    let (wide, thread) = widths(&mut vcx);
    assert!(wide > list && thread < post);
    assert!(vcx.debug_bounds("thread-resize").is_some());
}
