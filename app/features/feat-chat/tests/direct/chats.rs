//! The Direct panel's Chats tab (UI-53): search, the pinned conversations,
//! what a row shows and its x.

use std::sync::Arc;

use feat_chat::DmAction;
use gpui::{Modifiers, TestAppContext, px, size};
use owncord_client::types::{
    ActionOutcome, DeltaGroup, DeltaKind, DmRow, GameActivity, PresenceRow, Rev, ServerPolicies,
    UserId, UserStatus, WsErrorCode,
};
use owncord_viewmodel::fixtures;

use super::groups::labels;
use super::{DM, Rig, ch, open_rows, session};

const GROUP: i64 = 200;

/// Three conversations, most recent first: ann with a spoiler, the group
/// Trip (fox and heron) and bo with only a file.
pub(super) fn rows() -> Vec<Arc<DmRow>> {
    let mut ann = (*fixtures::dm(DM, "ann", 2, "it ends with ||a **dragon**||")).clone();
    if let Some(p) = Arc::make_mut(&mut ann.peers).first_mut() {
        p.display_name = Arc::from("Annie Vale");
    }
    vec![
        Arc::new(ann),
        fixtures::group(GROUP, "Trip", Some(1), &[2, 3], "**bring** `snacks`"),
        fixtures::dm(DM + 1, "bo", 40, ""),
    ]
}

pub(super) fn apply(r: &mut Rig, rev: u64, kinds: Vec<DeltaKind>) {
    let models = r.models.clone();
    r.vcx.update(|_, cx| {
        models.update(cx, |m, cx| {
            m.apply_group(DeltaGroup::new(session(), Rev(rev), kinds), cx);
        });
    });
    r.vcx.run_until_parked();
}

fn pins(ids: &[i64]) -> DeltaKind {
    DeltaKind::SidebarPinsChanged {
        channels: ids.iter().copied().map(ch).collect(),
    }
}

fn support() -> DeltaKind {
    let mut policies = ServerPolicies::default();
    policies.sidebar_pins = true;
    DeltaKind::PoliciesChanged {
        policies: Arc::new(policies),
    }
}

fn chats(r: &mut Rig) -> (Vec<String>, Vec<String>) {
    r.shell
        .read_with(&r.vcx, |s, cx| s.dock().read(cx).chats_view(cx))
        .unwrap()
}

fn open_panel(cx: &mut TestAppContext) -> Rig {
    let mut r = open_rows(cx, size(px(1280.), px(720.)), rows());
    r.click("direct-button");
    r
}

/// The search finds a conversation by its title, a handle a nickname hides
/// and a group's members; it starts empty the next time the panel opens.
#[gpui::test]
fn the_search_finds_by_any_name(cx: &mut TestAppContext) {
    let mut r = open_panel(cx);
    let recent = |r: &mut Rig| chats(r).1;
    assert_eq!(recent(&mut r), ["Annie Vale", "Trip", "bo"]);
    r.click("direct-search");
    r.vcx.simulate_input("ANN");
    assert_eq!(recent(&mut r), ["Annie Vale"]);
    r.vcx.simulate_keystrokes("backspace backspace backspace");
    r.vcx.simulate_input("heron");
    assert_eq!(recent(&mut r), ["Trip"]);
    r.vcx.simulate_input("x");
    r.vcx.run_until_parked();
    assert!(r.drawn("direct-none-found") && !r.drawn("direct-empty"));

    r.click("direct-button");
    r.click("direct-button");
    assert_eq!(recent(&mut r).len(), 3);
}

/// While streaming, an invite as the last message does not name its server.
#[gpui::test]
fn an_invite_as_last_message_hides_its_server_while_streaming(cx: &mut TestAppContext) {
    let invite = "owncord://invite/abc?host=chat.example.org";
    let rows = vec![fixtures::dm(DM, "ann", 2, invite)];
    let mut r = open_rows(cx, size(px(1280.), px(720.)), rows);
    r.click("direct-button");
    let line =
        |r: &mut Rig| (r.shell).read_with(&r.vcx, |s, cx| s.dock().read(cx).chat_previews(cx));
    assert_eq!(line(&mut r), ["Join chat.example.org"]);
    r.vcx.update(|_, cx| owncord_ui::streamer::set(true, cx));
    assert_eq!(line(&mut r), ["Join with an invite link"]);
}

/// Pinned conversations come first in the order they were pinned; the menu
/// asks the server and the list moves with its answer only.
#[gpui::test]
fn a_pin_moves_the_row_when_the_server_says_so(cx: &mut TestAppContext) {
    let mut r = open_panel(cx);
    let menu = r.dm_menu(DM);
    assert_eq!(
        labels(&menu),
        ["Mute conversation", "Close DM"],
        "a server without pins"
    );

    apply(&mut r, 50, vec![support(), pins(&[])]);
    let menu = r.dm_menu(DM + 1);
    assert_eq!(
        labels(&menu),
        ["Pin conversation", "Mute conversation", "Close DM"]
    );
    r.sent.11.set(Some(ActionOutcome::Done));
    r.pick(&menu, "Pin conversation");
    assert_eq!(*r.sent.10.borrow(), [(ch(DM + 1), true)]);
    assert_eq!(chats(&mut r).0, Vec::<String>::new(), "not before the list");
    assert!(r.toasts().is_empty());

    // The list names a channel too, which is no conversation.
    apply(&mut r, 51, vec![pins(&[DM + 1, 1, GROUP])]);
    assert_eq!(
        chats(&mut r),
        (
            vec!["bo".to_owned(), "Trip".to_owned()],
            vec!["Annie Vale".to_owned()]
        )
    );
    // Row 0 is bo's: a click opens it.
    r.click("direct-row-0");
    assert_eq!(r.open_dm(), Some(ch(DM + 1)));
    let menu = r.dm_menu(DM + 1);
    r.pick(&menu, "Unpin conversation");
    assert_eq!(r.sent.10.borrow().last(), Some(&(ch(DM + 1), false)));
}

/// A muted conversation's name is dimmed until somebody mentions the user;
/// its menu reads, pins and mutes in that order.
#[gpui::test]
fn a_muted_chat_is_dimmed_but_for_a_mention(cx: &mut TestAppContext) {
    let mut r = open_panel(cx);
    apply(&mut r, 50, vec![support(), pins(&[])]);
    let menu = r.dm_menu(DM);
    let mute = menu.iter().find(|i| i.label() == "Mute conversation");
    let forever = mute.unwrap().items().last().unwrap().clone();
    r.vcx.update(|window, cx| forever.activate(window, cx));
    r.vcx.run_until_parked();
    assert!(r.drawn("direct-row-quiet-0") && !r.drawn("direct-row-quiet-1"));

    let models = r.models.clone();
    let unread = |r: &mut Rig, mentions| {
        r.vcx
            .update(|_, cx| fixtures::set_unread(&models, session(), DM, 3, mentions, cx));
        r.vcx.run_until_parked();
    };
    unread(&mut r, 0);
    assert!(r.drawn("direct-row-quiet-0"), "messages alone stay quiet");
    let menu = r.dm_menu(DM);
    assert_eq!(
        labels(&menu),
        [
            "Mark as read",
            "Pin conversation",
            "Unmute conversation",
            "Close DM"
        ]
    );
    unread(&mut r, 1);
    assert!(!r.drawn("direct-row-quiet-0"));
}

/// A refused pin, or one with no answer, leaves the list and says so.
#[gpui::test]
fn a_pin_that_failed_says_so(cx: &mut TestAppContext) {
    let mut r = open_panel(cx);
    apply(&mut r, 50, vec![support(), pins(&[GROUP])]);
    let mut try_pin = |outcome| {
        r.sent.11.set(outcome);
        let menu = r.dm_menu(DM);
        r.pick(&menu, "Pin conversation");
        assert_eq!(chats(&mut r).0, ["Trip"]);
        r.toasts().pop()
    };
    assert_eq!(
        try_pin(Some(ActionOutcome::Refused(Some(WsErrorCode::BadRequest)))).as_deref(),
        Some("You can't pin more conversations. Unpin one first.")
    );
    assert_eq!(
        try_pin(Some(ActionOutcome::Unconfirmed)).as_deref(),
        Some("Couldn't pin the conversation. Try again.")
    );
    assert_eq!(
        try_pin(None).as_deref(),
        Some("Couldn't pin the conversation. Try again.")
    );
}

/// A row shows plain words with its spoilers hidden, a group's size, the
/// marks of a tab and of the conversation on screen, and a game instead of
/// the last line.
#[gpui::test]
fn a_row_shows_plain_words_and_its_marks(cx: &mut TestAppContext) {
    let mut r = open_panel(cx);
    let text = |r: &mut Rig, n: i64| {
        r.shell
            .read_with(&r.vcx, |s, cx| s.dock().read(cx).tab_text(ch(n), cx))
            .unwrap()
            .0
    };
    assert_eq!(text(&mut r, DM), "it ends with (spoiler)");
    assert_eq!(text(&mut r, GROUP), "bring snacks");
    assert_eq!(text(&mut r, DM + 1), "", "only a file");
    assert!(r.drawn("direct-row-members-1") && !r.drawn("direct-row-members-0"));
    assert!(!r.drawn("direct-row-tab-0") && !r.drawn("direct-row-active-0"));

    r.click("direct-row-0");
    r.click("direct-button");
    assert!(r.drawn("direct-row-tab-0") && r.drawn("direct-row-active-0"));
    assert!(!r.drawn("direct-row-activity-0"));

    let mut playing = PresenceRow::new(UserStatus::Online);
    playing.activity = GameActivity::new("Factorio", 0);
    apply(
        &mut r,
        50,
        vec![DeltaKind::PresenceChanged {
            user: UserId::new(2).unwrap(),
            presence: Arc::new(playing),
        }],
    );
    assert!(r.drawn("direct-row-activity-0"));
    assert!(!r.drawn("direct-row-activity-1"), "fox is in the group too");

    // During their call the row says so, as the tab does.
    r.vcx
        .update(|_, cx| fixtures::set_voice(&r.models, session(), DM, &[2], cx));
    r.vcx.run_until_parked();
    assert!(r.drawn("dm-call-mark-100") && !r.drawn("direct-row-activity-0"));
    r.vcx
        .update(|_, cx| fixtures::set_voice(&r.models, session(), DM, &[], cx));
    r.vcx.run_until_parked();
    assert!(r.drawn("direct-row-activity-0"));
}

/// A window too low for the whole panel still has its tabs and its buttons.
#[gpui::test]
fn the_panel_fits_a_low_window(cx: &mut TestAppContext) {
    let mut r = open_rows(cx, size(px(640.), px(360.)), rows());
    r.click("direct-button");
    let panel = r.bounds("direct-panel");
    assert!(panel.top() >= px(0.) && panel.size.height > px(200.));
    r.click("dm-tab-people");
    assert!(r.drawn("dm-people"));
}

/// The x closes a 1:1 at once and asks before it leaves a group, unless
/// Shift is held; it never opens the row.
#[gpui::test]
fn the_x_closes_a_chat_and_asks_for_a_group(cx: &mut TestAppContext) {
    let mut r = open_panel(cx);
    r.click("direct-row-close-0");
    assert_eq!(r.asked(), [DmAction::Close { channel: ch(DM) }]);
    assert_eq!(r.open_dm(), None);
    assert!(r.drawn("direct-panel"));

    r.click("direct-row-close-1");
    assert_eq!(r.asked().len(), 1, "it asks first");
    r.vcx.simulate_keystrokes("escape");
    r.vcx.run_until_parked();
    if !r.drawn("direct-panel") {
        r.click("direct-button");
    }
    let x = r.bounds("direct-row-close-1").center();
    r.vcx.simulate_mouse_move(x, None, Modifiers::shift());
    r.vcx.simulate_click(x, Modifiers::shift());
    r.vcx.run_until_parked();
    assert_eq!(
        r.asked().last(),
        Some(&DmAction::Close { channel: ch(GROUP) })
    );
    assert_eq!(r.asked().len(), 2);
}

/// From the search field Tab goes to the first conversation; Down and Enter
/// open the next one.
#[gpui::test]
fn a_chat_opens_with_the_keyboard(cx: &mut TestAppContext) {
    let mut r = open_panel(cx);
    r.click("direct-search");
    for key in ["tab", "down", "enter"] {
        r.vcx.simulate_keystrokes(key);
        let keystroke = gpui::Keystroke::parse(key).unwrap();
        r.vcx.simulate_event(gpui::KeyUpEvent { keystroke });
        r.vcx.run_until_parked();
    }
    assert_eq!(r.open_dm(), Some(ch(GROUP)));
}
