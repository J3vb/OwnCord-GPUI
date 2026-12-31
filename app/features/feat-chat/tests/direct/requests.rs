//! The Direct panel's Requests tab (UI-12, D-136): the count, the rows, the
//! four decisions, the DM an accept opens, a refusal in place, the button's
//! count, and the two races it has to survive.

use std::sync::Arc;

use gpui::{TestAppContext, px, size};
use owncord_client::DmError;
use owncord_client::types::{ChannelId, ConnectionState, InboxState, RequestRow, SessionId};
use owncord_viewmodel::{DirectTab, fixtures};

use super::{DM, Rig, ch, open, session};
use feat_chat::Dismissal;

/// The first request's held DM; request `n` (1-based) holds `HELD + n`.
const HELD: i64 = 500;

/// Request `n` from "sender{n}", holding "hi {n}".
fn req(n: i64) -> Arc<RequestRow> {
    fixtures::request(
        n,
        HELD + n,
        20 + n,
        &format!("sender{n}"),
        Some(&format!("hi {n}")),
    )
}

const HANDLED: &str =
    "sender2's request was already handled, perhaps on another device. The list was refreshed.";

impl Rig {
    /// Core's list of waiting requests, newest first.
    fn set_requests(&mut self, rows: Vec<Arc<RequestRow>>) {
        let models = self.models.clone();
        self.vcx
            .update(|_, cx| fixtures::set_requests(&models, session(), rows, cx));
        self.vcx.run_until_parked();
    }

    /// The Direct button, then the Requests tab.
    fn open_requests(&mut self) {
        if !self.drawn("direct-panel") {
            self.click("direct-button");
        }
        self.click("dm-tab-requests");
    }

    fn rows(&mut self) -> Vec<feat_chat::views::RequestView> {
        self.shell
            .read_with(&self.vcx, |s, cx| s.dock().read(cx).requests_view(cx))
    }

    fn count(&mut self) -> usize {
        self.shell
            .read_with(&self.vcx, |s, cx| s.dock().read(cx).requests_count(cx))
    }

    /// The tab's status line and the line about the last decision.
    fn lines(&mut self) -> (Option<String>, Option<String>) {
        self.shell
            .read_with(&self.vcx, |s, cx| s.dock().read(cx).requests_lines(cx))
    }

    fn outcome(&mut self) -> Option<String> {
        self.lines().1
    }

    fn set_inbox(&mut self, state: InboxState) {
        let models = self.models.clone();
        self.vcx
            .update(|_, cx| fixtures::set_inbox(&models, session(), state, cx));
        self.vcx.run_until_parked();
    }

    fn confirm_open(&mut self) -> bool {
        self.shell
            .read_with(&self.vcx, |s, cx| s.dock().read(cx).request_confirm_open())
    }

    /// The decisions asked for: (request, `None` for an accept).
    fn decisions(&self) -> Vec<(i64, Option<Dismissal>)> {
        self.sent
            .7
            .borrow()
            .iter()
            .map(|(_, id, how)| (id.get(), *how))
            .collect()
    }

    fn answer_accept(&mut self, result: Result<ChannelId, DmError>) {
        let done = self.sent.8.borrow_mut().remove(0);
        self.vcx.update(|_, cx| done(result, cx));
        self.vcx.run_until_parked();
    }

    fn answer_dismiss(&mut self, result: Result<(), DmError>) {
        let done = self.sent.9.borrow_mut().remove(0);
        self.vcx.update(|_, cx| done(result, cx));
        self.vcx.run_until_parked();
    }
}

/// The tab shows the number waiting and a row per request (sender, held
/// message, "no text" words for none); with none it says so.
#[gpui::test]
fn the_tab_shows_its_count_and_the_rows(cx: &mut TestAppContext) {
    let mut r = open(cx, size(px(1280.), px(720.)), 1);
    r.click("direct-button");
    assert!(r.drawn("dm-tab-requests"));
    assert!(!r.drawn("dm-tab-requests-count"), "no count at zero");
    r.click("dm-tab-requests");
    assert_eq!(r.nav(|n| n.direct_tab()), DirectTab::Requests);
    assert!(r.drawn("requests-empty"), "the empty state's words");
    assert!(r.rows().is_empty());

    let bare = fixtures::request(2, HELD + 2, 22, "quiet", None);
    r.set_requests(vec![bare, req(1)]);
    assert!(r.drawn("dm-tab-requests-count"));
    assert_eq!(r.count(), 2);
    assert!(!r.drawn("requests-empty"));
    let rows = r.rows();
    assert_eq!(
        rows.iter()
            .map(|v| (v.name.as_str(), v.preview.as_str(), v.busy))
            .collect::<Vec<_>>(),
        [
            ("quiet", "This message has no text to preview.", false),
            ("sender1", "hi 1", false),
        ]
    );
    for name in [
        "request-row-0",
        "request-row-1",
        "request-accept-0",
        "request-ignore-0",
        "request-delete-0",
        "request-block-1",
    ] {
        assert!(r.drawn(name), "{name}");
    }

    // Another tab keeps the count on the Requests tab.
    r.click("dm-tab-chats");
    assert!(r.drawn("dm-tab-requests-count") && !r.drawn("dm-requests"));
}

/// While streaming, an invite in a held message does not name its server.
#[gpui::test]
fn an_invite_hides_its_server_while_streaming(cx: &mut TestAppContext) {
    let mut r = open(cx, size(px(1280.), px(720.)), 1);
    let invite = "owncord://invite/abc?host=chat.example.org";
    let held = fixtures::request(1, HELD + 1, 21, "sender1", Some(invite));
    r.set_requests(vec![held]);
    r.open_requests();
    let line = |r: &mut Rig| r.rows().remove(0).preview;
    assert_eq!(line(&mut r), "Join chat.example.org");
    r.vcx.update(|_, cx| owncord_ui::streamer::set(true, cx));
    assert_eq!(line(&mut r), "Join with an invite link");
}

/// Accept and Decline go at once; Delete and Block ask first, and Cancel
/// sends nothing. Each calls its own decision for its own request (the
/// second row's, so a wrong row would show).
#[gpui::test]
fn each_action_calls_its_decision(cx: &mut TestAppContext) {
    let table = [
        ("accept", "request-accept-1", None, false),
        ("ignore", "request-ignore-1", Some(Dismissal::Ignore), false),
        ("delete", "request-delete-1", Some(Dismissal::Delete), true),
        ("block", "request-block-1", Some(Dismissal::Block), true),
    ];
    for (slug, button, how, asks) in table {
        let mut r = open(cx, size(px(1280.), px(720.)), 1);
        r.set_requests(vec![req(2), req(1)]);
        r.open_requests();
        r.click(button);
        if asks {
            assert!(r.confirm_open(), "{slug} asks first");
            assert!(
                r.decisions().is_empty(),
                "nothing is sent before the confirm"
            );
            // Cancel sends nothing and the row stays free.
            r.click("request-dialog-cancel");
            assert!(!r.confirm_open() && r.decisions().is_empty());
            assert!(!r.rows()[1].busy);
            r.click(button);
            r.click("request-dialog-confirm");
        }
        assert_eq!(r.decisions(), [(1, how)], "{slug}");
        assert!(r.rows()[1].busy && !r.rows()[0].busy, "{slug}");
    }
}

/// Accept opens the new DM as a pick does: the popup in a wide window, the
/// main chat in a narrow one.
#[gpui::test]
fn accept_opens_the_dm(cx: &mut TestAppContext) {
    for (width, wide) in [(1280., true), (700., false)] {
        let mut r = open(cx, size(px(width), px(720.)), 1);
        r.set_requests(vec![req(1)]);
        r.open_requests();
        r.click("request-accept-0");
        assert_eq!(r.decisions(), [(1, None)]);
        assert_eq!(r.open_dm(), None, "nothing opens before the answer");
        assert!(r.rows()[0].busy);

        // Core's answer: the request left and the DM is in the list.
        let held = ch(HELD + 1);
        let models = r.models.clone();
        r.vcx.update(|_, cx| {
            fixtures::set_dms(
                &models,
                session(),
                vec![
                    fixtures::dm(HELD + 1, "sender1", 21, "hi 1"),
                    fixtures::dm(DM, "ann0", 2, "hello 0"),
                ],
                cx,
            );
        });
        r.set_requests(vec![]);
        r.answer_accept(Ok(held));
        if wide {
            assert_eq!(r.open_dm(), Some(held), "the popup shows the DM");
            assert!(!r.drawn("direct-panel"));
        } else {
            assert_eq!(r.main_channel(), Some(held), "the main chat shows it");
        }
        assert!(r.rows().is_empty());
    }
}

/// A refusal shows its words in the row, frees it for another try, and a
/// stale one says the request is gone.
#[gpui::test]
fn a_refusal_shows_its_words(cx: &mut TestAppContext) {
    let mut r = open(cx, size(px(1280.), px(720.)), 1);
    r.set_requests(vec![req(2), req(1)]);
    r.open_requests();

    r.click("request-ignore-0");
    assert!(r.rows()[0].busy && r.rows()[0].error.is_none());
    r.answer_dismiss(Err(DmError::Failed));
    let row = r.rows().remove(0);
    assert!(!row.busy);
    assert_eq!(
        row.error.as_deref(),
        Some(
            "Your choice for sender2's request didn't go through. Check your connection and try again."
        )
    );
    assert!(r.drawn("request-error-0"));
    assert!(r.rows()[1].error.is_none(), "the other row is untouched");

    // Try again: the line goes while the new try is out.
    r.click("request-ignore-0");
    assert_eq!(r.decisions().len(), 2);
    assert!(r.rows()[0].error.is_none());
    r.answer_dismiss(Err(DmError::Stale));
    assert_eq!(r.outcome().as_deref(), Some(HANDLED));
    assert!(r.rows()[0].error.is_none() && !r.rows()[0].busy);

    // An accept's refusal reads the same way.
    r.click("request-accept-0");
    r.answer_accept(Err(DmError::Failed));
    assert!(r.rows()[0].error.is_some() && !r.rows()[0].busy);
    assert_eq!(r.open_dm(), None, "a refused accept opens nothing");
}

/// The accept went through but its conversation could not be read: the words
/// stand above the list, which the request leaves.
#[gpui::test]
fn an_accepted_request_that_is_not_open_yet_says_so(cx: &mut TestAppContext) {
    let mut r = open(cx, size(px(1280.), px(720.)), 1);
    r.set_requests(vec![req(1)]);
    r.open_requests();
    r.click("request-accept-0");
    r.answer_accept(Err(DmError::NotOpenYet));
    let words = r.outcome().expect("said above the list");
    assert!(words.contains("sender1"), "{words}");
    assert!(r.rows()[0].error.is_none());
    assert_eq!(r.open_dm(), None);
    r.set_requests(vec![]);
    assert_eq!(r.outcome(), Some(words), "it stays when the row is gone");
}

/// A second click while a decision is out sends nothing, whichever button.
#[gpui::test]
fn a_double_click_sends_one_decision(cx: &mut TestAppContext) {
    let mut r = open(cx, size(px(1280.), px(720.)), 1);
    r.set_requests(vec![req(1)]);
    r.open_requests();
    r.click("request-ignore-0");
    r.click("request-ignore-0");
    r.click("request-accept-0");
    r.click("request-delete-0");
    assert!(!r.confirm_open(), "a busy row does not even ask");
    assert_eq!(r.decisions(), [(1, Some(Dismissal::Ignore))]);
    assert!(r.rows()[0].busy);
}

/// The Direct button's number is the unread direct messages plus the waiting
/// requests.
#[gpui::test]
fn the_direct_button_count_includes_requests(cx: &mut TestAppContext) {
    let mut r = open(cx, size(px(1280.), px(720.)), 2);
    assert!(!r.drawn("direct-badge"));
    r.set_requests(vec![req(1)]);
    assert!(r.drawn("direct-badge"));
    let models = r.models.clone();
    r.vcx
        .update(|_, cx| fixtures::set_unread(&models, session(), DM, 2, 0, cx));
    r.vcx.run_until_parked();
    assert!(r.drawn("direct-badge"));
    // The request leaves, and the unread messages stay.
    r.set_requests(vec![]);
    assert!(r.drawn("direct-badge"));
    let models = r.models.clone();
    r.vcx
        .update(|_, cx| fixtures::set_unread(&models, session(), DM, 0, 0, cx));
    r.vcx.run_until_parked();
    assert!(!r.drawn("direct-badge"));
}

/// Edge case (a): the answer of an accept that arrives after the viewer
/// switched servers opens nothing on the other server.
#[gpui::test]
fn a_late_accept_answer_after_a_server_switch_opens_nothing(cx: &mut TestAppContext) {
    let other = SessionId::new(4).unwrap();
    let mut r = open(cx, size(px(1280.), px(720.)), 1);
    r.set_requests(vec![req(1)]);
    r.open_requests();
    r.click("request-accept-0");
    assert_eq!(r.decisions(), [(1, None)]);

    r.nav(|n| n.open_server(other));
    r.vcx.run_until_parked();
    r.answer_accept(Ok(ch(HELD + 1)));
    assert_eq!(r.open_dm(), None, "no popup on the server the viewer is on");
    assert_eq!(r.main_channel(), None);
    assert!(r.tabs().is_empty(), "and no tab there");

    // Back on the server that asked, nothing was opened for it either.
    r.nav(|n| n.open_server(session()));
    r.vcx.run_until_parked();
    assert_eq!(r.open_dm(), None);
    assert_eq!(r.decisions().len(), 1);
}

/// The viewer opens another conversation while the server answers: that one
/// stays, and the accepted one gets its tab.
#[gpui::test]
fn a_late_accept_answer_leaves_another_conversation_open(cx: &mut TestAppContext) {
    let mut r = open(cx, size(px(1280.), px(720.)), 1);
    r.set_requests(vec![req(1)]);
    r.open_requests();
    r.click("request-accept-0");
    r.open_tab(0);
    r.answer_accept(Ok(ch(HELD + 1)));
    assert_eq!(r.open_dm(), Some(ch(DM)));
    assert_eq!(r.tabs(), [ch(HELD + 1), ch(DM)]);
}

/// Edge case (b): a request another device decided leaves by a frame while
/// its Block confirm is open, or its decision is out: the confirm and the
/// row go, nothing more is sent, and nothing sticks to a later request
/// with the same id.
#[gpui::test]
fn a_request_removed_by_a_frame_takes_its_confirm_and_row_state_with_it(cx: &mut TestAppContext) {
    // The Block confirm is open.
    let mut r = open(cx, size(px(1280.), px(720.)), 1);
    r.set_requests(vec![req(2), req(1)]);
    r.open_requests();
    r.click("request-block-1");
    assert!(r.confirm_open() && r.drawn("request-dialog-confirm"));
    r.set_requests(vec![req(2)]);
    assert!(
        !r.confirm_open() && !r.drawn("request-dialog-confirm"),
        "the confirm went with its request"
    );
    assert!(r.decisions().is_empty(), "and nothing was sent");
    // A confirm for a request that stays is left alone.
    r.click("request-block-0");
    assert!(r.confirm_open());
    r.set_requests(vec![
        fixtures::request(3, HELD + 3, 23, "sender3", None),
        req(2),
    ]);
    assert!(r.confirm_open(), "another request's change leaves it open");
    r.click("request-dialog-cancel");

    // The decision is out when the frame comes.
    r.click("request-ignore-1");
    assert_eq!(r.decisions(), [(2, Some(Dismissal::Ignore))]);
    r.set_requests(vec![fixtures::request(3, HELD + 3, 23, "sender3", None)]);
    assert_eq!(r.rows().len(), 1);
    // Its late answer finds no row: the line above the list says it.
    r.answer_dismiss(Err(DmError::Stale));
    assert_eq!(r.outcome().as_deref(), Some(HANDLED));
    assert!(r.rows()[0].error.is_none() && !r.rows()[0].busy);
    assert_eq!(r.decisions().len(), 1);
    // The same request back (another frame): it is not busy, not failed.
    r.set_requests(vec![
        req(2),
        fixtures::request(3, HELD + 3, 23, "sender3", None),
    ]);
    let rows = r.rows();
    assert!(
        rows.iter().all(|v| !v.busy && v.error.is_none()),
        "{rows:?}"
    );
    assert_eq!(r.decisions().len(), 1);
}

/// The status line says why the list may be missing: it is being read, it
/// could not be read (with Retry), or the server is away. An unread list
/// never says that nothing waits.
#[gpui::test]
fn the_tab_says_where_its_list_stands(cx: &mut TestAppContext) {
    let mut r = open(cx, size(px(1280.), px(720.)), 1);
    r.open_requests();
    assert!(r.drawn("requests-empty") && !r.drawn("requests-status"));

    r.set_inbox(InboxState::Reading);
    assert_eq!(r.lines().0.as_deref(), Some("Loading message requests…"));
    assert!(!r.drawn("requests-empty") && !r.drawn("requests-retry"));

    r.set_inbox(InboxState::Failed);
    assert_eq!(
        r.lines().0.as_deref(),
        Some(
            "Message requests couldn't be loaded. Try again, or they load again when you reconnect."
        )
    );
    assert!(!r.drawn("requests-empty"));
    r.click("requests-retry");
    assert_eq!(r.sent.14.get(), 1, "Retry reads the list again");
    // What a frame brought shows under the line.
    r.set_requests(vec![req(1)]);
    assert!(r.drawn("request-row-0") && r.drawn("requests-status"));

    // Away: no Retry, a reconnect reads the list by itself.
    let models = r.models.clone();
    r.vcx.update(|_, cx| {
        let servers = models.read(cx).servers.clone();
        servers.update(cx, |s, cx| {
            s.set_state(session(), &ConnectionState::ServerBusy);
            cx.notify();
        });
    });
    r.vcx.run_until_parked();
    assert_eq!(
        r.lines().0.as_deref(),
        Some("Reconnecting. This list may be out of date.")
    );
    assert!(!r.drawn("requests-retry"));
}

/// A decision that went through says so above the list, although its row is
/// gone by then; the next decision, or closing the panel, takes the line
/// away.
#[gpui::test]
fn a_decision_says_what_it_did(cx: &mut TestAppContext) {
    let table = [
        ("request-ignore-0", false, "Declined sender2's request."),
        ("request-delete-0", true, "Deleted sender2's request."),
        (
            "request-block-0",
            true,
            "Blocked sender2 and removed their request.",
        ),
    ];
    for (button, asks, words) in table {
        let mut r = open(cx, size(px(1280.), px(720.)), 1);
        r.set_requests(vec![req(2), req(1)]);
        r.open_requests();
        r.click(button);
        if asks {
            r.click("request-dialog-confirm");
        }
        assert_eq!(r.outcome(), None, "nothing before the answer");
        r.set_requests(vec![req(1)]);
        r.answer_dismiss(Ok(()));
        assert_eq!(r.outcome().as_deref(), Some(words));
        assert!(r.drawn("requests-outcome"));

        r.click("request-ignore-0");
        assert_eq!(r.outcome(), None, "the next decision clears it");
        r.answer_dismiss(Ok(()));
        assert!(r.outcome().is_some());
        r.click("direct-button");
        r.open_requests();
        assert_eq!(r.outcome(), None, "and so does closing the panel");
    }
}
