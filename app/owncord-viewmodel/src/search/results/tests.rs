//! Tests of `search`.

use super::*;

fn hit(id: i64, channel: i64) -> serde_json::Value {
    serde_json::json!({
        "message_id": id, "channel_id": channel, "channel_name": format!("c{channel}"),
        "user": {"id": 1, "username": "u"}, "content": "x",
        "timestamp": "2026-03-14T10:30:00Z"
    })
}

fn page(hits: &[(i64, i64)], next: Option<i64>) -> SearchPage {
    let results: Vec<_> = hits.iter().map(|(i, c)| hit(*i, *c)).collect();
    serde_json::from_value(serde_json::json!({"results": results, "next_before": next})).unwrap()
}

fn req(q: &str) -> SearchRequest {
    SearchRequest {
        tz: None,
        ..SearchRequest::new(q)
    }
}

fn ids(r: &SearchResults) -> Vec<i64> {
    r.hits().iter().map(|h| h.message_id.get()).collect()
}

#[test]
fn debug_never_shows_the_search_words() {
    let mut r = SearchResults::new();
    drop(r.start(req("secret plans")));
    let text = format!("{r:?}");
    assert!(
        !text.contains("secret") && !text.contains("plans"),
        "{text}"
    );
}

#[test]
fn hits_group_by_channel_and_pages_merge_into_their_groups() {
    let mut r = SearchResults::new();
    let t = r.start(req("deploy from:alex"));
    assert_eq!(r.terms(), ["deploy"]);
    assert!(r.finish(&t, Ok(page(&[(9, 1), (8, 2), (7, 1)], Some(7)))));
    assert_eq!(ids(&r), [9, 7, 8]);
    let more = r.load_more().unwrap();
    assert_eq!(more.request.before.map(MessageId::get), Some(7));
    assert!(r.load_more().is_none(), "one page at a time");
    assert!(r.finish(&more, Ok(page(&[(7, 1), (6, 2), (5, 3)], None))));
    assert_eq!(ids(&r), [9, 7, 8, 6, 5], "the repeated hit is dropped");
    let groups = r.groups();
    assert_eq!(groups.len(), 3);
    assert_eq!(groups[1].hits, 2..4);
    assert_eq!(groups[2].name, "c3");
    assert!(!r.has_more());
    assert!(r.load_more().is_none());
}

/// Edge case 1: typing on starts a newer search before the older one's
/// reply lands; the late reply is dropped, and so is one after clearing.
#[test]
fn a_reply_to_an_older_search_is_dropped() {
    let mut r = SearchResults::new();
    let old = r.start(req("one"));
    let new = r.start(req("two"));
    assert!(!r.finish(&old, Ok(page(&[(1, 1)], None))));
    assert_eq!(r.status(), SearchStatus::Loading);
    assert!(r.finish(&new, Ok(page(&[(2, 1)], None))));
    assert_eq!(ids(&r), [2]);
    r.clear();
    assert!(!r.finish(&new, Ok(page(&[(3, 1)], None))));
    assert_eq!(r.status(), SearchStatus::Idle);
    assert!(r.hits().is_empty());
}

#[test]
fn failures_keep_what_was_shown_and_retry() {
    let mut r = SearchResults::new();
    let t = r.start(req("x"));
    assert!(r.finish(&t, Err(SearchFailure::RateLimited)));
    assert_eq!(r.status(), SearchStatus::Failed(SearchFailure::RateLimited));
    let t = r.retry().unwrap();
    assert!(r.finish(&t, Ok(page(&[(5, 1)], Some(5)))));
    let more = r.load_more().unwrap();
    assert!(r.finish(&more, Err(SearchFailure::Network)));
    assert_eq!(r.status(), SearchStatus::MoreFailed(SearchFailure::Network));
    assert_eq!(ids(&r), [5]);
    let again = r.retry().unwrap();
    assert_eq!(again.request.before.map(MessageId::get), Some(5));
    assert!(r.finish(&again, Ok(page(&[(4, 1)], None))));
    assert_eq!(ids(&r), [5, 4]);
}

#[test]
fn a_cursor_that_does_not_move_ends_paging() {
    let mut r = SearchResults::new();
    let t = r.start(req("x"));
    r.finish(&t, Ok(page(&[(5, 1)], Some(5))));
    let more = r.load_more().unwrap();
    r.finish(&more, Ok(page(&[], Some(5))));
    assert!(!r.has_more());
}

#[test]
fn short_queries_wait() {
    assert!(!is_searchable(" a "));
    assert!(is_searchable("ab"));
    assert!(is_searchable("日本"));
}

#[test]
fn filters_become_chips_and_come_out_again() {
    let q = r#"lobby from:Jonas  has:link note from:"ann lee" pinned:"#;
    let chips = filter_chips(q);
    let shown: Vec<_> = chips
        .iter()
        .map(|c| (c.key.as_str(), c.value.as_str()))
        .collect();
    assert_eq!(
        shown,
        [("from", "Jonas"), ("has", "link"), ("from", "ann lee")],
        "a filter with no value is not a chip"
    );
    assert_eq!(
        remove_filter(q, &chips[0]),
        r#"lobby has:link note from:"ann lee" pinned:"#
    );
    assert_eq!(
        remove_filter(q, &chips[2]),
        "lobby from:Jonas  has:link note pinned:"
    );
    assert_eq!(remove_filter("from:a", &filter_chips("from:a")[0]), "");
    assert!(filter_chips("note:x 12:30 http://a.b").is_empty());
    assert_eq!(filter_chips("FROM:Al")[0].key, "from");
}

#[test]
fn a_full_best_match_page_with_no_cursor_is_too_broad() {
    let mut r = SearchResults::new();
    let t = r.start(req("x"));
    let hits: Vec<(i64, i64)> = (1..=i64::from(SEARCH_PAGE)).map(|i| (i, 1)).collect();
    assert!(!r.too_broad(), "not before the reply");
    r.finish(&t, Ok(page(&hits, None)));
    assert!(r.too_broad());
    let mut recent = req("x");
    recent.sort = SearchSort::Recent;
    let t = r.start(recent);
    r.finish(&t, Ok(page(&hits, None)));
    assert!(!r.too_broad(), "newest first pages on");
    let t = r.start(req("x"));
    r.finish(&t, Ok(page(&hits[..3], None)));
    assert!(!r.too_broad(), "a short page is all there is");
}

fn preview(content: &str, terms: &[String]) -> Preview {
    hit_preview(&plain_line(content, "Spoiler".into()), terms)
}

#[test]
fn a_preview_marks_the_words_in_plain_text() {
    let p = preview("The **lobby** link", &["lobby".to_owned()]);
    assert_eq!(p.text, "The lobby link");
    assert_eq!(p.hits.len(), 1);
    assert_eq!((p.hits[0].start, p.hits[0].end), (4, 9));
}

#[test]
fn a_spoiler_stays_hidden_in_a_preview() {
    let terms = ["lobby".to_owned()];
    let p = preview("a ||the **lobby** code|| b ||x|| lobby", &terms);
    assert_eq!(p.text, "a Spoiler b Spoiler lobby");
    assert_eq!(p.hits.len(), 1, "no mark inside");
    assert_eq!(preview("||lobby||", &terms).text, "Spoiler");
}

#[test]
fn an_invite_reads_as_the_words_that_stand_for_it() {
    let text = "at owncord://invite/ab?host=chat.example ||x owncord://invite/cd|| **now**";
    let words = StandIns {
        spoiler: "Spoiler",
        invite: Some("Join"),
    };
    assert_eq!(plain_line(text, words), "at Join Spoiler now");
    let shown = "at owncord://invite/ab?host=chat.example Spoiler now";
    assert_eq!(plain_line(text, "Spoiler".into()), shown);
    let two = "owncord://invite/ab owncord://invite/cd";
    assert_eq!(plain_line(two, words), "Join Join");
}

#[test]
fn line_breaks_in_a_preview_become_spaces() {
    let p = preview("one\ntwo\r\nlobby\u{2028}end", &["lobby".to_owned()]);
    assert_eq!(p.text, "one two  lobby end");
    assert_eq!((p.hits[0].start, p.hits[0].end), (9, 14));
}

#[test]
fn a_heading_and_a_list_do_not_run_into_what_follows() {
    let text = "# Release plan\n**Bold** and _more_\n- one\n- ||two||\nend";
    assert_eq!(
        plain_line(text, "Spoiler".into()),
        "Release plan Bold and more one Spoiler end"
    );
    assert_eq!(
        plain_lines("# Plan\nToday", "".into()).lines().next(),
        Some("Plan")
    );
}

#[test]
fn a_hit_time_is_read_in_the_zone_given() {
    let h = serde_json::from_value::<SearchHit>(hit(1, 1)).unwrap();
    let utc = hit_time(&h, &TimeZone::UTC).unwrap();
    assert_eq!((utc.hour(), utc.minute()), (10, 30));
    let mut bad = h;
    bad.timestamp.0 = "soon".into();
    assert!(hit_time(&bad, &TimeZone::UTC).is_none());
}
