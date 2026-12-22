//! `message_link_previews` (protocol.md): cards replace what a row holds
//! unless the row holds cards for a newer text, and a frame that races a
//! page read is applied to what the page brings.

use super::*;

const CH: i64 = 7;
const T0: &str = "2026-12-16 00:00:00";
const T1: &str = "2026-12-16 00:00:01";
const T2: &str = "2026-12-16 00:00:02";

fn w() -> WindowKey {
    WindowKey(ChannelId::new(CH).unwrap())
}

fn wire(id: i64, edited_at: Option<&str>) -> ChatMessage {
    serde_json::from_value(serde_json::json!({
        "id": id, "channel_id": CH,
        "user": {"id": 2, "username": "u2"},
        "content": format!("see https://e.example/{id}"),
        "timestamp": T0, "edited_at": edited_at
    }))
    .unwrap()
}

fn page(ids: impl IntoIterator<Item = i64>, has_more: bool) -> MessagePage {
    MessagePage {
        messages: ids.into_iter().map(|id| wire(id, None)).collect(),
        has_more,
    }
}

fn opened(total: i64, n: i64) -> DomainState {
    let mut s = DomainState::new();
    s.set_me(Me {
        id: UserId::new(1).unwrap(),
        name: Arc::from("me"),
    });
    s.open_window(w(), false);
    let t = s.begin_fetch(w()).unwrap();
    let p = page((total - n + 1..=total).rev(), total > n);
    s.finish_fetch(t, &[p], true, true, Rev(1));
    s
}

fn frame(id: i64, version: &str, title: Option<&str>) -> MessageLinkPreviews {
    let cards = match title {
        Some(t) => serde_json::json!([{ "url": format!("https://e.example/{id}"), "title": t }]),
        None => serde_json::json!([]),
    };
    serde_json::from_value(serde_json::json!({
        "message_id": id, "channel_id": CH, "content_version": version,
        "link_previews": cards
    }))
    .unwrap()
}

fn cards(s: &DomainState, id: i64) -> Vec<String> {
    let row = s
        .window(w())
        .unwrap()
        .rows()
        .find(|r| r.server_id() == MessageId::new(id))
        .unwrap()
        .clone();
    row.link_cards
        .cards
        .iter()
        .map(|c| c.title.clone().unwrap_or_default())
        .collect()
}

#[test]
fn a_frame_replaces_a_loaded_rows_cards_unless_older() {
    let mut s = opened(10, 10);
    let d = s.apply_message_link_previews(&frame(5, T1, Some("one")));
    assert!(matches!(&d[..], [DeltaKind::MessageReplaced { row, .. }]
        if row.link_cards.cards.len() == 1));
    assert_eq!(cards(&s, 5), ["one"]);

    assert!(
        s.apply_message_link_previews(&frame(5, T0, Some("stale")))
            .is_empty()
    );
    assert_eq!(cards(&s, 5), ["one"]);

    assert_eq!(
        s.apply_message_link_previews(&frame(5, T1, Some("same second")))
            .len(),
        1
    );
    assert_eq!(cards(&s, 5), ["same second"]);
    assert!(
        s.apply_message_link_previews(&frame(5, T1, Some("same second")))
            .is_empty(),
        "no change, no delta"
    );

    assert_eq!(s.apply_message_link_previews(&frame(5, T2, None)).len(), 1);
    assert!(cards(&s, 5).is_empty(), "an empty array removes the cards");
}

#[test]
fn a_frame_for_an_unknown_window_or_message_does_nothing() {
    let mut s = opened(10, 10);
    let mut other = frame(5, T1, Some("x"));
    other.channel_id = ChannelId::new(CH + 1).unwrap();
    assert!(s.apply_message_link_previews(&other).is_empty());
    assert!(
        s.apply_message_link_previews(&frame(999, T1, Some("x")))
            .is_empty()
    );
}

/// Edge case 1: the cards arrive while an older page that read the message
/// without them is in flight; the page's row gets them.
#[test]
fn a_frame_racing_a_page_is_kept() {
    let mut s = opened(250, 100);
    let (t, _) = s.begin_page(w(), PageDir::Older).unwrap();
    assert!(
        s.apply_message_link_previews(&frame(120, T0, Some("late")))
            .is_empty()
    );
    let top = t.from.get() - 1;
    s.finish_page(t, Ok(&page((top - 99..=top).rev(), true)));
    assert_eq!(cards(&s, 120), ["late"]);
}

/// Edge case 2: a frame built for the text before an edit races a page that
/// already reads the edited text (no cards yet); the old cards are not
/// brought back.
#[test]
fn a_stale_frame_racing_a_page_of_newer_text_is_dropped() {
    let mut s = opened(250, 100);
    let (t, _) = s.begin_page(w(), PageDir::Older).unwrap();
    s.apply_message_link_previews(&frame(120, T0, Some("for the old text")));
    let top = t.from.get() - 1;
    let mut p = page((top - 99..=top).rev(), true);
    p.messages = p
        .messages
        .iter()
        .map(|m| {
            if m.id.get() == 120 {
                wire(120, Some(T2))
            } else {
                m.clone()
            }
        })
        .collect();
    s.finish_page(t, Ok(&p));
    assert!(cards(&s, 120).is_empty());
}

#[test]
fn an_edit_keeps_the_cards_until_the_server_says_otherwise() {
    let mut s = opened(10, 10);
    s.apply_message_link_previews(&frame(5, T0, Some("kept")));
    let e: ChatEdited = serde_json::from_value(serde_json::json!({
        "message_id": 5, "channel_id": CH, "content": "new text", "edited_at": T2
    }))
    .unwrap();
    s.apply_chat_edited(&e);
    assert_eq!(cards(&s, 5), ["kept"]);
    s.apply_message_link_previews(&frame(5, T2, None));
    assert!(cards(&s, 5).is_empty());
}

/// A frame that only moves the version on (same cards) is kept without a
/// redraw, so a late frame for an older version cannot bring old cards back.
#[test]
fn a_newer_frame_with_the_same_cards_still_blocks_older_ones() {
    let mut s = opened(10, 10);
    assert!(
        s.apply_message_link_previews(&frame(5, T2, None))
            .is_empty(),
        "nothing to redraw"
    );
    assert!(
        s.apply_message_link_previews(&frame(5, T1, Some("stale")))
            .is_empty()
    );
    assert!(cards(&s, 5).is_empty());
}
