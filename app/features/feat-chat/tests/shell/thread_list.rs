//! The channel's thread list in its pop-out (UI-80).

use super::*;
use owncord_client::types::{JumpLanding, ThreadInfo, ThreadPage, ThreadQuery, Timestamp};

/// A page of threads `(id, name, archived)`; `next` empty for the last one.
pub(super) fn page(threads: &[(i64, &str, bool)], next: &str) -> Option<ThreadPage> {
    let threads = (threads.iter())
        .map(|(id, name, archived)| ThreadInfo {
            id: ch(*id),
            parent_id: ch(fixtures::GENERAL),
            name: (*name).into(),
            owner_id: None,
            starter_message_id: None,
            archived: *archived,
            locked: false,
            auto_archive_minutes: 1440,
            message_count: 3,
            last_message_at: None,
            created_at: Timestamp("2026-12-19T10:00:00Z".into()),
            post: None,
        })
        .collect::<Vec<_>>()
        .into();
    Some(ThreadPage {
        threads,
        has_more: !next.is_empty(),
        next_before: next.into(),
    })
}

pub(super) fn answers(sent: &Sent, pages: impl IntoIterator<Item = Option<ThreadPage>>) {
    let mut queue = sent.thread_pages.borrow_mut();
    queue.extend(pages.into_iter().map(|p| (Duration::ZERO, p)));
}

fn query(archived: bool, before: Option<&str>) -> (ChannelId, ThreadQuery) {
    let before = before.map(Into::into);
    let query = ThreadQuery {
        archived,
        before,
        ..ThreadQuery::default()
    };
    (ch(fixtures::GENERAL), query)
}

/// The Threads button is there only on a server with threads. It opens the
/// open threads over the members; the archived ones follow on request, and a
/// press on one opens it beside the chat.
#[gpui::test]
fn the_threads_button_lists_the_channels_threads(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    assert!(vcx.debug_bounds("toggle-threads").is_none());
    threads_on(&models, &mut vcx, 2);
    thread_delta(&models, &mut vcx, 3, vec![map_vote(true)]);
    let members = bounds(&mut vcx, "member-list");
    answers(
        &sent,
        [
            page(&[(50, "Map vote", false)], "c1"),
            page(&[(51, "Bug night", false)], ""),
            page(&[(52, "Old plans", true)], ""),
        ],
    );
    click(&mut vcx, "toggle-threads");
    bounds(&mut vcx, "threads-panel");
    bounds(&mut vcx, "threads-active");
    bounds(&mut vcx, "thread-row-50");
    assert_eq!(bounds(&mut vcx, "member-list"), members, "still there");
    assert!(vcx.debug_bounds("threads-archived").is_none());

    click(&mut vcx, "threads-more");
    bounds(&mut vcx, "thread-row-51");
    click(&mut vcx, "threads-more");
    let (heading, old) = (
        bounds(&mut vcx, "threads-archived"),
        bounds(&mut vcx, "thread-row-52"),
    );
    assert!(bounds(&mut vcx, "thread-row-51").bottom() <= heading.top());
    assert!(heading.bottom() <= old.top());
    assert!(vcx.debug_bounds("threads-more").is_none(), "all shown");
    assert_eq!(
        *sent.thread_lists.borrow(),
        [
            query(false, None),
            query(false, Some("c1")),
            query(true, None)
        ]
    );

    click(&mut vcx, "thread-row-50");
    assert!(vcx.debug_bounds("threads-panel").is_none(), "it closes");
    assert_eq!(thread_shown(&shell, &mut vcx), Some(ch(50)));
    assert!(sent.thread_reads.borrow().is_empty(), "it is known");
}

/// A channel with only archived threads shows them at once, one without any
/// says so, and a page that did not come can be asked again.
#[gpui::test]
fn an_empty_list_reads_on_and_a_failed_page_is_asked_again(cx: &mut TestAppContext) {
    let (_shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    threads_on(&models, &mut vcx, 2);
    answers(&sent, [None, page(&[], ""), page(&[], "")]);
    click(&mut vcx, "toggle-threads");
    bounds(&mut vcx, "threads-failed");
    click(&mut vcx, "threads-more");
    bounds(&mut vcx, "threads-empty");
    assert_eq!(
        *sent.thread_lists.borrow(),
        [query(false, None), query(false, None), query(true, None)]
    );
    click(&mut vcx, "threads-panel-close");
    assert!(vcx.debug_bounds("threads-panel").is_none());

    answers(&sent, [page(&[], ""), page(&[(52, "Old plans", true)], "")]);
    click(&mut vcx, "toggle-threads");
    bounds(&mut vcx, "thread-row-52");
    assert!(vcx.debug_bounds("threads-active").is_none());
}

/// A page still on its way when the list closes lands nowhere: not in the
/// list opened after it, nor after the channel was left.
#[gpui::test]
fn a_late_page_is_dropped_once_the_list_closed(cx: &mut TestAppContext) {
    let (_shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    threads_on(&models, &mut vcx, 2);
    let slow = Duration::from_secs(5);
    (sent.thread_pages.borrow_mut()).push_back((slow, page(&[(50, "Late", false)], "")));
    click(&mut vcx, "toggle-threads");
    bounds(&mut vcx, "threads-loading");
    vcx.simulate_keystrokes("escape");
    assert!(vcx.debug_bounds("threads-panel").is_none());

    answers(&sent, [page(&[(51, "Bug night", false)], "")]);
    click(&mut vcx, "toggle-threads");
    vcx.executor().advance_clock(slow);
    vcx.run_until_parked();
    bounds(&mut vcx, "thread-row-51");
    assert!(vcx.debug_bounds("thread-row-50").is_none());

    vcx.simulate_keystrokes("alt-down");
    assert!(vcx.debug_bounds("threads-panel").is_none());
}

/// A listed thread that is no longer known is read before it opens; one that
/// is gone is said to be, and nothing opens.
#[gpui::test]
fn a_listed_thread_that_is_gone_does_not_open(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    threads_on(&models, &mut vcx, 2);
    answers(&sent, [page(&[(51, "Bug night", false)], "")]);
    sent.thread_landing.set(Some(JumpLanding::Gone));
    click(&mut vcx, "toggle-threads");
    click(&mut vcx, "thread-row-51");
    assert_eq!(*sent.thread_reads.borrow(), [ch(51)]);
    assert_eq!(thread_shown(&shell, &mut vcx), None);
    assert_eq!(toast_texts(&mut vcx), ["This thread no longer exists."]);
}

/// Pins and threads take turns, and their buttons still fit a small window.
#[gpui::test]
fn one_popout_is_open_at_a_time(cx: &mut TestAppContext) {
    let (_shell, _sent, mut vcx, models) = open_with_models(cx, size(px(640.), px(480.)));
    threads_on(&models, &mut vcx, 2);
    assert!(bounds(&mut vcx, "toggle-members").right() <= px(640.));
    click(&mut vcx, "toggle-threads");
    bounds(&mut vcx, "threads-panel");
    click(&mut vcx, "toggle-pins");
    bounds(&mut vcx, "pins-panel");
    assert!(vcx.debug_bounds("threads-panel").is_none());
    click(&mut vcx, "toggle-threads");
    assert!(vcx.debug_bounds("pins-panel").is_none());
    click(&mut vcx, "toggle-threads");
    assert!(vcx.debug_bounds("threads-panel").is_none());
}

/// The threads of the list are rows for the keyboard.
#[gpui::test]
fn a_thread_opens_from_the_list_with_the_keyboard(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    threads_on(&models, &mut vcx, 2);
    thread_delta(&models, &mut vcx, 3, vec![map_vote(true)]);
    let threads = [(51, "Bug night", false), (50, "Map vote", false)];
    answers(&sent, [page(&threads, "")]);
    click(&mut vcx, "toggle-threads");
    row_keys::tab_to(&shell, &mut vcx, "popout");
    row_keys::press(&mut vcx, "down enter");
    assert_eq!(thread_shown(&shell, &mut vcx), Some(ch(50)));
}
