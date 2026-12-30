//! Long names, long lines and small windows: what does not fit is shortened
//! or wraps, and nothing leaves the window.

use gpui::Point;
use owncord_client::types::{
    Byline, ChatMessageKind, DeltaKind, FailReason, GroupEvent, MessageKey, MessageRow, ReplyRef,
    ReplySnippet, RowState,
};
use owncord_ui::theme::{Adjust, Density, Theme, ThemeTokens};

use super::*;

const LONG: &str = "Alexandra van Dijk-Montgomery the Younger";

fn replace(models: &Entity<ViewModels>, vcx: &mut VisualTestContext, rev: u64, row: MessageRow) {
    let window = WindowKey(ch(fixtures::GENERAL));
    let row = Arc::new(row);
    apply(models, vcx, rev, DeltaKind::MessageReplaced { window, row });
}

/// Turns the wheel over `at`.
pub(super) fn scroll_by(vcx: &mut VisualTestContext, at: Point<Pixels>, by: Point<Pixels>) {
    vcx.simulate_event(ScrollEvent {
        position: at,
        delta: ScrollDelta::Pixels(by),
        ..Default::default()
    });
    vcx.run_until_parked();
}

/// The line of a pinned message goes on under itself; its time stays.
#[gpui::test]
fn a_long_system_line_wraps(cx: &mut TestAppContext) {
    let (_, _, mut vcx, models) = open_with_models(cx, size(px(400.), px(480.)));
    let kind = ChatMessageKind::PinAdd;
    let row = fixtures::group_row(fixtures::GENERAL, 13, 999, kind, GroupEvent::default());
    let mut row = (*row).clone();
    row.author_name = Arc::from(LONG);
    append(&models, &mut vcx, 2, Arc::new(row));
    let (row, text) = (
        bounds(&mut vcx, "kind-row-12"),
        bounds(&mut vcx, "kind-text-12"),
    );
    assert!(text.size.height > px(30.), "two lines or more: {text:?}");
    assert!(text.right() < row.right() - px(30.), "room for the time");
}

#[gpui::test]
fn a_long_channel_name_stays_in_the_header(cx: &mut TestAppContext) {
    let (_, _, mut vcx, models) = open_with_models(cx, size(px(640.), px(480.)));
    let channels = fixtures::channels();
    let channels = channels.iter().map(|c| {
        let mut c = (**c).clone();
        if c.id == ch(fixtures::GENERAL) {
            c.name = Arc::from("general-".repeat(12));
        }
        Arc::new(c)
    });
    let channels = channels.collect();
    apply(
        &models,
        &mut vcx,
        2,
        DeltaKind::ChannelTreeChanged { channels },
    );
    let (title, topic, pins, pane) = (
        bounds(&mut vcx, "main-title"),
        bounds(&mut vcx, "channel-topic"),
        bounds(&mut vcx, "toggle-pins"),
        bounds(&mut vcx, "main-pane"),
    );
    assert!(title.right() < topic.left() && topic.right() <= pins.left());
    assert!(pins.right() <= pane.right(), "the buttons keep their room");
}

#[gpui::test]
fn a_long_name_leaves_room_for_the_quoted_text(cx: &mut TestAppContext) {
    let (_, _, mut vcx, models) = open_with_models(cx, size(px(400.), px(480.)));
    let rows = fixtures::messages(fixtures::GENERAL, 13);
    let mut reply = (*rows[12]).clone();
    reply.reply = Some(Arc::new(ReplyRef {
        id: rows[11].server_id().unwrap(),
        snippet: Some(ReplySnippet::Live {
            author: None,
            author_name: Arc::from(LONG),
            byline: Byline::Member,
            avatar: None,
            text: Arc::new(owncord_ui::parse_markup("what was said")),
            has_attachments: false,
        }),
    }));
    append(&models, &mut vcx, 2, Arc::new(reply));
    let (line, name) = (
        bounds(&mut vcx, "reply-line"),
        bounds(&mut vcx, "reply-author"),
    );
    assert!(name.size.width <= line.size.width / 2.);
}

/// Why a message was not sent goes on under itself; Retry and Delete stay.
#[gpui::test]
fn a_failed_send_wraps(cx: &mut TestAppContext) {
    let (_, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(480.)));
    let mut row = (*fixtures::messages(fixtures::GENERAL, 13)[12]).clone();
    let id = ClientMessageId::new(1_800_000_000_000, [1; 16]).unwrap();
    row.key = MessageKey::Local(id);
    row.client_message_id = Some(id);
    row.state = RowState::Failed(FailReason::Timeout);
    append(&models, &mut vcx, 2, Arc::new(row));
    let one = bounds(&mut vcx, "send-failed-why-12").size.height;
    vcx.simulate_resize(size(px(320.), px(480.)));
    vcx.run_until_parked();
    let row = bounds(&mut vcx, "message-row-12");
    let why = bounds(&mut vcx, "send-failed-why-12");
    assert!(why.size.height >= one * 2., "two lines or more: {why:?}");
    for name in ["send-failed-why-12", "send-retry-12", "send-delete-12"] {
        let part = bounds(&mut vcx, name);
        assert!(part.right() <= row.right(), "{name}: {part:?}");
        assert!(part.bottom() <= row.bottom(), "{name}: {part:?}");
    }
}

/// The hint of the message box ends in "…" where it does not fit, and is
/// whole again where it does.
#[gpui::test]
fn a_long_hint_of_the_message_box_is_shortened(cx: &mut TestAppContext) {
    let (shell, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(480.)));
    let hint = |vcx: &mut VisualTestContext| {
        vcx.run_until_parked();
        vcx.read_entity(&shell, |s, cx| {
            let b = s.composer();
            [b.placeholder(cx), b.placeholder_drawn(cx)]
        })
    };
    let [whole, drawn] = hint(&mut vcx);
    assert_eq!(whole, drawn);
    vcx.simulate_resize(size(px(320.), px(240.)));
    // The reason of a locked box is longer than the channel's name.
    posting(&models, &mut vcx, 2, (false, true), None);
    let [whole, drawn] = hint(&mut vcx);
    let start = drawn.strip_suffix('…').expect("it is shortened");
    assert!(!start.is_empty() && whole.starts_with(start), "{drawn}");
    vcx.simulate_resize(size(px(1280.), px(480.)));
    let [whole, drawn] = hint(&mut vcx);
    assert_eq!(whole, drawn);
}

/// At 200 % zoom the smallest window is 320 by 240.
#[gpui::test]
fn the_search_window_is_no_wider_than_the_window(cx: &mut TestAppContext) {
    let (_, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    script(&sent, 0, Err(SearchFailure::Network));
    search_for(&mut vcx, "words");
    vcx.simulate_resize(size(px(320.), px(480.)));
    vcx.run_until_parked();
    let panel = bounds(&mut vcx, "search-window");
    assert!(
        panel.left() >= px(0.) && panel.right() <= px(320.),
        "{panel:?}"
    );
}

#[gpui::test]
fn the_viewers_close_button_stays_in_a_small_window(cx: &mut TestAppContext) {
    let (shell, mut vcx, _, _, _) = with_pictures(cx, "trip", &["p0", "p1"], 0);
    click(&mut vcx, "picture-12-0");
    vcx.simulate_resize(size(px(320.), px(240.)));
    vcx.run_until_parked();
    let close = bounds(&mut vcx, "image-viewer-close");
    assert!(close.right() <= px(320.), "{close:?}");
    click(&mut vcx, "image-viewer-close");
    assert_eq!(viewer(&shell, &mut vcx), None);
}

/// A picture of 32 by 32 pixels: the box says what is wrong and has its
/// button, and the cover of a spoiler has its word.
#[gpui::test]
fn a_small_picture_has_room_for_its_words(cx: &mut TestAppContext) {
    let (_, mut vcx, models, _, row) = with_pictures(cx, "icon", &["SPOILER_p0"], 1);
    let mut row = (*row).clone();
    let mut small = row.attachments[0].clone();
    (small.width, small.height) = (Some(32), Some(32));
    row.attachments = Arc::from([small]);
    replace(&models, &mut vcx, 3, row);
    let cover = bounds(&mut vcx, "picture-spoiler-12-0").size;
    assert!(
        cover.width >= px(100.) && cover.height >= px(40.),
        "{cover:?}"
    );
    click(&mut vcx, "picture-spoiler-12-0");
    assert!(drawn_soon(&mut vcx, "picture-retry"));
    let (block, retry) = (
        bounds(&mut vcx, "pictures-12-0"),
        bounds(&mut vcx, "picture-retry"),
    );
    assert!(retry.top() > block.top() && retry.bottom() <= block.bottom());
    assert!(retry.left() >= block.left() && retry.right() <= block.right());
}

/// Headings and small text follow the size of the text around them.
#[gpui::test]
fn a_heading_is_smaller_in_the_compact_look(cx: &mut TestAppContext) {
    let (_, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let said = &fixtures::messages_with(fixtures::GENERAL, &["# Rules"])[0];
    let mut row = (*fixtures::messages(fixtures::GENERAL, 12)[11]).clone();
    row.content = Arc::clone(&said.content);
    row.rich = Arc::clone(&said.rich);
    replace(&models, &mut vcx, 2, row);
    let normal = bounds(&mut vcx, "message-body-11").size.height;
    vcx.update(|window, cx| {
        let compact = Adjust {
            density: Density::Compact,
            ..Adjust::default()
        };
        Theme::install(ThemeTokens::gunmetal().adjusted(compact), cx);
        window.refresh();
    });
    vcx.run_until_parked();
    let compact = bounds(&mut vcx, "message-body-11").size.height;
    assert!(compact < normal, "{compact:?} {normal:?}");
}
