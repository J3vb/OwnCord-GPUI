//! Long names, long lines and small windows: what does not fit is shortened
//! or wraps, and nothing leaves the window.

use owncord_client::types::{
    Byline, ChatMessageKind, DeltaKind, GroupEvent, MessageRow, ReplyRef, ReplySnippet,
};
use owncord_ui::theme::{Adjust, Density, Theme, ThemeTokens};

use super::*;

const LONG: &str = "Alexandra van Dijk-Montgomery the Younger";

fn replace(models: &Entity<ViewModels>, vcx: &mut VisualTestContext, rev: u64, row: MessageRow) {
    let window = WindowKey(ch(fixtures::GENERAL));
    let row = Arc::new(row);
    apply(models, vcx, rev, DeltaKind::MessageReplaced { window, row });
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
    let (title, topic, pane) = (
        bounds(&mut vcx, "main-title"),
        bounds(&mut vcx, "channel-topic"),
        bounds(&mut vcx, "main-pane"),
    );
    assert!(title.right() < topic.left() && topic.right() <= pane.right());
    assert!(
        topic.size.width > px(60.),
        "the topic keeps room: {topic:?}"
    );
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

/// At 200 % zoom the smallest window is 320 by 240.
#[gpui::test]
fn the_search_panel_is_no_wider_than_the_window(cx: &mut TestAppContext) {
    let (_, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    script(&sent, 0, Err(SearchFailure::Network));
    search_for(&mut vcx, "words");
    vcx.simulate_resize(size(px(320.), px(480.)));
    vcx.run_until_parked();
    let panel = bounds(&mut vcx, "search-panel");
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
