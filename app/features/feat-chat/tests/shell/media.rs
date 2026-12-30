//! The media window (UI-98): its pages, filters, spoilers and jumps.

use owncord_client::channel_media::{
    ChannelMediaItem, ChannelMediaMonth, ChannelMediaMonths, ChannelMediaPage, ChannelMediaUser,
    MediaKind, MediaOrder, MediaQuery,
};
use owncord_client::my_uploads::StorageUsage;
use owncord_client::types::{
    Attachment, DeltaGroup, DeltaKind, MemberRow, MessageId, MessageKey, Rev, UserId,
};
use owncord_viewmodel::SettingsTab;

use super::*;

pub const STORAGE: StorageUsage = StorageUsage {
    used_bytes: 5 * 1024 * 1024,
    quota_bytes: 1024 * 1024 * 1024,
};

/// What the window asked, and the answers to come: how long each takes, and
/// the page or `None` for a failure. Out of answers, pages are empty.
#[derive(Default)]
pub struct Asked {
    pages: RefCell<Vec<(ChannelId, MediaQuery)>>,
    answers: RefCell<VecDeque<(Duration, Option<ChannelMediaPage>)>>,
    months: RefCell<Vec<MediaQuery>>,
}

impl Asked {
    pub fn page(
        &self,
        channel: ChannelId,
        query: MediaQuery,
        cx: &mut App,
    ) -> gpui::Task<Option<ChannelMediaPage>> {
        self.pages.borrow_mut().push((channel, query));
        let next = self.answers.borrow_mut().pop_front();
        let (wait, page) = next.unwrap_or_else(|| (Duration::ZERO, Some(page(&[], ""))));
        let timer = cx.background_executor().timer(wait);
        cx.background_executor().spawn(async move {
            timer.await;
            page
        })
    }

    pub fn months(&self, query: MediaQuery) -> gpui::Task<Option<ChannelMediaMonths>> {
        self.months.borrow_mut().push(query);
        let months = [("2026-12", 4), ("2025-11", 1)]
            .map(|(month, count)| ChannelMediaMonth {
                month: month.into(),
                count,
            })
            .into();
        gpui::Task::ready(Some(ChannelMediaMonths { months }))
    }

    fn answer(&self, wait_ms: u64, page: Option<ChannelMediaPage>) {
        let wait = Duration::from_millis(wait_ms);
        self.answers.borrow_mut().push_back((wait, page));
    }

    fn last(&self) -> MediaQuery {
        self.pages.borrow().last().unwrap().1.clone()
    }
}

/// A page of files, each `name` in message `message`; its id is its name.
pub fn page(files: &[(&str, usize)], next: &str) -> ChannelMediaPage {
    let item = |(name, message): &(&str, usize)| ChannelMediaItem {
        attachment: Attachment {
            id: (*name).into(),
            filename: (*name).into(),
            size: 2048,
            mime_type: None,
            url: None,
            width: None,
            height: None,
            duration_ms: None,
            waveform: None,
        },
        message_id: row_id(*message),
        user: ChannelMediaUser {
            id: UserId::new(2).unwrap(),
            username: "alice".into(),
        },
        timestamp: "2026-12-19 10:00:00".into(),
    };
    ChannelMediaPage {
        items: files.iter().map(item).collect(),
        next_cursor: next.into(),
    }
}

fn names(shell: &Entity<ServerShell>, vcx: &mut VisualTestContext) -> Vec<String> {
    vcx.read_entity(shell, |s, cx| s.media_names(cx)).unwrap()
}

fn drawn(vcx: &mut VisualTestContext, name: &'static str) -> bool {
    vcx.debug_bounds(name).is_some()
}

/// The pages come by themselves while the end is in view; the tabs, the
/// order and a month ask again from the start.
#[gpui::test]
fn the_window_lists_the_channels_files(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(800.)));
    sent.media
        .answer(0, Some(page(&[("a.png", 9), ("b.mp4", 9)], "c1")));
    sent.media.answer(0, Some(page(&[("c.png", 8)], "")));
    click(&mut vcx, "toggle-media");
    assert_eq!(names(&shell, &mut vcx), ["a.png", "b.mp4", "c.png"]);
    {
        let asked = sent.media.pages.borrow();
        assert_eq!(asked.len(), 2, "the last page is not asked past");
        assert_eq!(asked[0].0, ch(fixtures::GENERAL));
        assert_eq!(asked[1].1.cursor.as_deref(), Some("c1"));
    }
    let (a, c) = (
        bounds(&mut vcx, "media-item-a.png"),
        bounds(&mut vcx, "media-item-c.png"),
    );
    assert_eq!((a.top(), a.size), (c.top(), c.size), "one row");
    // The search has the keyboard.
    vcx.simulate_input("a");
    vcx.simulate_keystrokes("enter");
    assert_eq!(sent.media.last().name, "a");
    vcx.simulate_keystrokes("backspace enter");
    let panel = bounds(&mut vcx, "media-panel").size;
    assert_eq!(panel.width, px(560.), "a pop-out, as the pins are");
    assert!(panel.height > px(500.));

    click(&mut vcx, "media-tab-files");
    assert_eq!(sent.media.last().kind, MediaKind::Files);
    assert!(drawn(&mut vcx, "media-empty"));
    assert!(drawn(&mut vcx, "media-usage"));

    click(&mut vcx, "media-month-1");
    assert_eq!(sent.media.last().month.as_deref(), Some("2025-11"));
    let months = sent.media.months.borrow().len();
    click(&mut vcx, "media-order");
    vcx.simulate_keystrokes("down down enter");
    vcx.run_until_parked();
    let last = sent.media.last();
    assert_eq!(last.order, MediaOrder::Oldest);
    assert_eq!(last.month.as_deref(), Some("2025-11"), "from that month");
    assert_eq!(sent.media.months.borrow().len(), months, "the same months");

    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert!(!drawn(&mut vcx, "media-panel"));
}

/// Edge case (a): the search is asked once the typing rests, and an answer
/// to the filters of before does not land under the new ones.
#[gpui::test]
fn an_older_answer_does_not_land_under_a_newer_search(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(800.)));
    sent.media.answer(2000, Some(page(&[("old.png", 9)], "")));
    sent.media.answer(0, Some(page(&[("cat.png", 8)], "")));
    click(&mut vcx, "toggle-media");
    assert!(drawn(&mut vcx, "media-loading"));
    click(&mut vcx, "media-search");
    vcx.simulate_input("cat");
    vcx.run_until_parked();
    assert_eq!(sent.media.pages.borrow().len(), 1, "not per letter");
    vcx.executor().advance_clock(Duration::from_millis(300));
    vcx.run_until_parked();
    assert_eq!(sent.media.last().name, "cat");
    assert_eq!(names(&shell, &mut vcx), ["cat.png"]);
    vcx.executor().advance_clock(Duration::from_secs(3));
    vcx.run_until_parked();
    assert_eq!(names(&shell, &mut vcx), ["cat.png"]);

    vcx.simulate_input("x");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert!(drawn(&mut vcx, "media-no-match"), "Enter asks at once");
}

/// Edge case (b): a page that fails keeps what is there and waits for Retry;
/// a message deleted meanwhile takes its files along.
#[gpui::test]
fn a_failed_page_waits_and_a_deleted_message_leaves(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(800.)));
    sent.media.answer(0, Some(page(&[("a.png", 9)], "c1")));
    sent.media.answer(0, None);
    sent.media.answer(0, Some(page(&[("b.png", 8)], "")));
    click(&mut vcx, "toggle-media");
    assert_eq!(sent.media.pages.borrow().len(), 2, "no loop");
    assert!(drawn(&mut vcx, "media-failed"));
    click(&mut vcx, "media-retry");
    assert_eq!(names(&shell, &mut vcx), ["a.png", "b.png"]);

    apply(
        &models,
        &mut vcx,
        9,
        DeltaKind::MessageRemoved {
            window: WindowKey(ch(fixtures::GENERAL)),
            key: MessageKey::Server(row_id(9)),
        },
    );
    // Row 8 is loaded and holds no such file (any more).
    assert_eq!(names(&shell, &mut vcx), Vec::<String>::new());
    assert!(drawn(&mut vcx, "media-empty"));
}

/// A press shows the file's message and closes the window; a spoiler is
/// uncovered first. "Manage my uploads" opens the settings there.
#[gpui::test]
fn a_press_uncovers_a_spoiler_and_then_jumps(cx: &mut TestAppContext) {
    let (_, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(800.)));
    let covered = page(&[("SPOILER_a.png", 9)], "");
    sent.media.answer(0, Some(covered));
    click(&mut vcx, "toggle-media");
    click(&mut vcx, "media-item-SPOILER_a.png");
    assert!(jumps(&sent).is_empty());
    click(&mut vcx, "media-item-SPOILER_a.png");
    assert_eq!(jumps(&sent), [(ch(fixtures::GENERAL), row_id(9))]);
    assert!(!drawn(&mut vcx, "media-panel"));

    click(&mut vcx, "toggle-media");
    click(&mut vcx, "media-tab-files");
    click(&mut vcx, "media-manage");
    assert!(!drawn(&mut vcx, "media-panel"));
    let tab = vcx.update(|_, cx| models.read(cx).navigator.read(cx).settings());
    assert_eq!(tab, Some(SettingsTab::MyUploads));
}

/// The window is about one channel: it goes when another one comes on
/// screen under it, for example from a notification.
#[gpui::test]
fn another_channel_closes_the_window(cx: &mut TestAppContext) {
    let (shell, _, mut vcx, models) = open_with_models(cx, size(px(640.), px(480.)));
    click(&mut vcx, "toggle-media");
    assert!(drawn(&mut vcx, "media-panel"));
    let panel = bounds(&mut vcx, "media-panel");
    assert!(panel.left() > px(0.) && panel.right() < px(640.));
    let navigator = vcx.read_entity(&models, |m, _| m.navigator.clone());
    vcx.update(|_, cx| {
        navigator.update(cx, |n, cx| {
            n.open_channel(session(), ch(2));
            cx.notify();
        });
    });
    vcx.run_until_parked();
    assert_eq!(open_channel(&shell, &mut vcx), Some(ch(2)));
    assert!(!drawn(&mut vcx, "media-panel"));
}

/// Adds the members `numbers`, "person-000" on.
fn join(
    models: &Entity<ViewModels>,
    vcx: &mut VisualTestContext,
    rev: u64,
    numbers: std::ops::Range<i64>,
) {
    let members = numbers.map(|n| {
        let user = UserId::new(1000 + n).unwrap();
        let row = MemberRow::new(user, &format!("person-{n:03}"));
        DeltaKind::MemberChanged { row: Arc::new(row) }
    });
    let group = DeltaGroup::new(session(), Rev(rev), members.collect());
    vcx.update(|_, cx| models.update(cx, |m, cx| m.apply_group(group, cx)));
    vcx.run_until_parked();
}

/// "Posted by" opens the members with the keyboard in their search, builds
/// the rows in view only, and takes the one under the keyboard or a press.
#[gpui::test]
fn posted_by_finds_a_person(cx: &mut TestAppContext) {
    let (_, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(800.)));
    join(&models, &mut vcx, 50, 0..400);
    click(&mut vcx, "toggle-media");
    click(&mut vcx, "media-from");
    let rows = (0..420).filter(|n| drawn(&mut vcx, format!("media-from-{n}").leak()));
    let rows = rows.count();
    assert!((5..20).contains(&rows), "{rows}");
    let (button, list) = (
        bounds(&mut vcx, "media-from"),
        bounds(&mut vcx, "media-from-list"),
    );
    assert!(list.top() > button.bottom() && list.size.width > button.size.width);

    vcx.simulate_input("person-30");
    vcx.simulate_keystrokes("down down up enter");
    vcx.run_until_parked();
    let person = |n: i64| UserId::new(1000 + n);
    assert_eq!(sent.media.last().from, person(301));
    assert!(!drawn(&mut vcx, "media-from-list"));

    // It opens where the picked one stands, and "Anyone" is the first row.
    click(&mut vcx, "media-from");
    assert!(!drawn(&mut vcx, "media-from-0"));
    vcx.simulate_input("nobody-like-this");
    assert!(drawn(&mut vcx, "media-from-none"));
    let asked = sent.media.pages.borrow().len();
    vcx.simulate_keystrokes("enter");
    assert_eq!(sent.media.pages.borrow().len(), asked, "nobody to take");
    // Escape closes the list, not the window; the next one closes that.
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert!(!drawn(&mut vcx, "media-from-list"));
    assert!(drawn(&mut vcx, "media-panel"));
    click(&mut vcx, "media-from");
    vcx.simulate_input("person");
    vcx.simulate_keystrokes("ctrl-a backspace");
    vcx.run_until_parked();
    click(&mut vcx, "media-from-0");
    assert_eq!(sent.media.last().from, None);
    // A press on the button closes the list too.
    click(&mut vcx, "media-from");
    click(&mut vcx, "media-from");
    assert!(!drawn(&mut vcx, "media-from-list"));
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert!(!drawn(&mut vcx, "media-panel"));
}

/// Somebody who joins while the list is open does not move the keyboard to
/// another person.
#[gpui::test]
fn posted_by_keeps_its_person_when_others_join(cx: &mut TestAppContext) {
    let (_, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(800.)));
    join(&models, &mut vcx, 50, 5..8);
    click(&mut vcx, "toggle-media");
    click(&mut vcx, "media-from");
    vcx.simulate_input("person");
    vcx.simulate_keystrokes("down down");
    join(&models, &mut vcx, 51, 0..5);
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert_eq!(sent.media.last().from, UserId::new(1007));
}

/// The files are one stop for Tab, the arrows go to another one and Enter
/// presses it.
#[gpui::test]
fn the_files_are_pressed_with_the_keyboard(cx: &mut TestAppContext) {
    let (_, sent, mut vcx) = open(cx, size(px(1280.), px(800.)));
    let files = page(&[("a.png", 9), ("SPOILER_b.png", 8), ("c.png", 7)], "");
    sent.media.answer(0, Some(files));
    click(&mut vcx, "toggle-media");
    let found = (0..20).any(|_| {
        super::row_keys::press(&mut vcx, "tab");
        drawn(&mut vcx, "media-ring")
    });
    assert!(found, "Tab reaches the files");
    let ring = bounds(&mut vcx, "media-ring");
    assert_eq!(ring, bounds(&mut vcx, "media-item-a.png"));
    super::row_keys::press(&mut vcx, "right enter");
    assert!(jumps(&sent).is_empty(), "the spoiler is uncovered first");
    super::row_keys::press(&mut vcx, "right enter");
    assert_eq!(jumps(&sent), [(ch(fixtures::GENERAL), row_id(7))]);
    assert!(!drawn(&mut vcx, "media-panel"));
}

/// A file's name reads as it is written, here as on its card.
#[gpui::test]
fn a_file_is_named_without_marks(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(800.)));
    let files = [("photo\u{202e}gnp.exe", 9), ("SPOILER_a.png", 8)];
    sent.media.answer(0, Some(page(&files, "")));
    click(&mut vcx, "toggle-media");
    assert_eq!(names(&shell, &mut vcx), ["photognp.exe", "a.png"]);
}

fn block(models: &Entity<ViewModels>, vcx: &mut VisualTestContext, users: &[i64]) {
    let users = users.iter().map(|u| UserId::new(*u).unwrap()).collect();
    vcx.update(|_, cx| fixtures::set_blocks(models, session(), users, cx));
    vcx.run_until_parked();
}

/// A page of files in messages that are not loaded in the chat.
fn older(files: &[(&str, usize)], next: &str) -> ChannelMediaPage {
    let mut page = page(files, next);
    for item in &mut page.items {
        item.message_id = MessageId::new(item.message_id.get() + 100).unwrap();
    }
    page
}

/// The files of blocked people are left out and the header says so, in both
/// tabs. With nothing else there the pages go on, and the channel does not
/// read as an empty one (UI-190).
#[gpui::test]
fn files_of_blocked_people_are_left_out(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(800.)));
    block(&models, &mut vcx, &[2]);
    sent.media.answer(0, Some(older(&[("a.png", 9)], "c1")));
    sent.media.answer(0, Some(older(&[("b.png", 8)], "c2")));
    let mut last = older(&[("c.png", 7), ("d.png", 7)], "");
    last.items[0].user.id = UserId::new(3).unwrap();
    sent.media.answer(0, Some(last));
    sent.media.answer(0, Some(older(&[("e.zip", 6)], "")));
    click(&mut vcx, "toggle-media");
    assert_eq!(sent.media.pages.borrow().len(), 3, "read on to the first");
    assert_eq!(names(&shell, &mut vcx), ["c.png"]);
    let (line, close) = (
        bounds(&mut vcx, "left-out"),
        bounds(&mut vcx, "media-panel-close"),
    );
    assert!(line.right() <= close.left() && line.left() > px(640.));

    // A new block and an unblock count at once.
    block(&models, &mut vcx, &[2, 3]);
    assert_eq!(names(&shell, &mut vcx), Vec::<String>::new());
    assert!(!drawn(&mut vcx, "media-empty"));
    assert!(drawn(&mut vcx, "left-out"));
    block(&models, &mut vcx, &[3]);
    assert_eq!(names(&shell, &mut vcx), ["a.png", "b.png", "d.png"]);

    // The other tab leaves out too, until Show, here pressed by keyboard.
    block(&models, &mut vcx, &[2, 3]);
    click(&mut vcx, "media-tab-files");
    assert_eq!(names(&shell, &mut vcx), Vec::<String>::new());
    assert!(!drawn(&mut vcx, "media-empty"));
    row_keys::press(&mut vcx, "shift-tab shift-tab shift-tab shift-tab enter");
    assert_eq!(names(&shell, &mut vcx), ["e.zip"]);
    assert!(drawn(&mut vcx, "media-panel") && !drawn(&mut vcx, "left-out"));
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert!(!drawn(&mut vcx, "media-panel"), "the keys go on working");

    sent.media.answer(0, Some(older(&[("a.png", 9)], "")));
    click(&mut vcx, "toggle-media");
    assert_eq!(names(&shell, &mut vcx), Vec::<String>::new());
    assert!(drawn(&mut vcx, "left-out"), "Show was for that window");
}

/// A block that empties the list asks for the next page itself: no row is
/// left that would.
#[gpui::test]
fn a_block_that_empties_the_window_reads_on(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(800.)));
    let many: Vec<_> = (0..80).map(|i| format!("{i}.png")).collect();
    let many: Vec<_> = many.iter().map(|n| (n.as_str(), 9)).collect();
    sent.media.answer(0, Some(older(&many, "c1")));
    let mut next = older(&[("last.png", 8)], "");
    next.items[0].user.id = UserId::new(3).unwrap();
    sent.media.answer(0, Some(next));
    click(&mut vcx, "toggle-media");
    assert_eq!(sent.media.pages.borrow().len(), 1, "its end is far");
    block(&models, &mut vcx, &[2]);
    assert_eq!(names(&shell, &mut vcx), ["last.png"]);
}

/// The panel is one of the channel's pop-outs: the pins take its place, and
/// a press beside it closes it.
#[gpui::test]
fn the_panel_is_one_of_the_pop_outs(cx: &mut TestAppContext) {
    let (_, _, mut vcx) = open(cx, size(px(1280.), px(800.)));
    click(&mut vcx, "toggle-media");
    click(&mut vcx, "toggle-pins");
    assert!(!drawn(&mut vcx, "media-panel") && drawn(&mut vcx, "pins-panel"));
    click(&mut vcx, "toggle-media");
    assert!(drawn(&mut vcx, "media-panel") && !drawn(&mut vcx, "pins-panel"));
    vcx.simulate_click(gpui::point(px(20.), px(400.)), gpui::Modifiers::none());
    vcx.run_until_parked();
    assert!(!drawn(&mut vcx, "media-panel"));
}
