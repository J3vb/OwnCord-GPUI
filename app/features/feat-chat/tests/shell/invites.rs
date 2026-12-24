//! "Invite people" (UI-108).

use owncord_client::platform::deep_link::InviteCode;
use owncord_client::types::Timestamp;
use owncord_viewmodel::Right;

use super::server_buttons::hold;
use super::*;

const SETTLE: Duration = Duration::from_millis(50);

fn shown(vcx: &mut VisualTestContext, name: &'static str) -> bool {
    vcx.debug_bounds(name).is_some()
}

/// Invite `id`, made by the user, without an end or a limit.
fn invite(id: i64) -> Invite {
    let code = InviteCode::new(&format!("{id:016}")).unwrap();
    Invite {
        id,
        link: format!("owncord://invite/{}", code.as_str()),
        code,
        made_by: "owl".into(),
        made_at: None,
        uses: 0,
        max_uses: None,
        expires_at: None,
    }
}

fn by(name: &str, id: i64) -> Invite {
    Invite {
        made_by: name.into(),
        ..invite(id)
    }
}

fn answer(sent: &Sent, answer: Result<Vec<Invite>, ModerationError>) {
    sent.invite_answers.borrow_mut().push_back(answer);
}

fn clipboard(vcx: &mut VisualTestContext) -> Option<String> {
    vcx.update(|_, cx| cx.read_from_clipboard().and_then(|c| c.text()))
}

fn open(vcx: &mut VisualTestContext) {
    click(vcx, "server-buttons");
    vcx.run_until_parked();
    assert!(shown(vcx, "invites"));
}

const WEEK: InviteCall = InviteCall::Create {
    hours: 168,
    max_uses: 0,
};

/// The button and the entries of the server's and a channel's menu are for
/// those who may invite, a voice channel's too.
#[gpui::test]
fn inviting_is_offered_by_right(cx: &mut TestAppContext) {
    let (shell, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let offered = |vcx: &mut VisualTestContext, id| {
        let items = shell.read_with(vcx, |s, cx| s.channel_menu(ch(id), cx));
        labels(&items).contains(&"Invite people".into())
    };
    assert!(!shown(&mut vcx, "server-buttons"));
    assert!(!offered(&mut vcx, 1) && !offered(&mut vcx, 10));
    hold(&models, &mut vcx, 70, &[Right::MANAGE_INVITES]);
    assert!(shown(&mut vcx, "server-buttons"));
    assert!(offered(&mut vcx, 1) && offered(&mut vcx, 10));
    // Notification settings, Hide Muted Channels, then this one.
    click(&mut vcx, "server-menu");
    vcx.simulate_keystrokes("up enter");
    vcx.run_until_parked();
    assert!(shown(&mut vcx, "invites"));
}

/// The user's own lasting link is on top, ready to copy; without one a new
/// one is made for a week. The others can be copied or ended.
#[gpui::test]
fn a_link_is_ready_to_copy(cx: &mut TestAppContext) {
    let (_, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    hold(&models, &mut vcx, 70, &[Right::MANAGE_INVITES]);
    let used_up = Invite {
        uses: 1,
        max_uses: Some(1),
        ..by("fox", 3)
    };
    let over = Invite {
        expires_at: Some(Timestamp("2020-01-01T00:00:00Z".into())),
        ..by("fox", 4)
    };
    answer(&sent, Ok(vec![invite(1), by("fox", 2), used_up, over]));
    open(&mut vcx);
    assert_eq!(sent.invites.take(), [InviteCall::List]);
    assert!(shown(&mut vcx, "invite-shared") && !shown(&mut vcx, "invite-1"));
    super::row_keys::press(&mut vcx, "enter");
    assert_eq!(clipboard(&mut vcx), Some(invite(1).link));
    click(&mut vcx, "invite-copy-2");
    assert_eq!(clipboard(&mut vcx), Some(invite(2).link));
    assert!(shown(&mut vcx, "invite-3") && !shown(&mut vcx, "invite-copy-3"));
    assert!(!shown(&mut vcx, "invite-4"), "its time is over");
    vcx.simulate_keystrokes("escape");
    assert!(!shown(&mut vcx, "invites"));

    answer(&sent, Ok(vec![by("fox", 2)]));
    answer(&sent, Ok(vec![by("", 9)]));
    open(&mut vcx);
    assert_eq!(sent.invites.take(), [InviteCall::List, WEEK]);
    click(&mut vcx, "invite-copy-link");
    assert_eq!(clipboard(&mut vcx), Some(invite(9).link));
}

/// While streaming the links are under a bar and can still be copied.
#[gpui::test]
fn streamer_mode_covers_the_links(cx: &mut TestAppContext) {
    let (_, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    hold(&models, &mut vcx, 70, &[Right::MANAGE_INVITES]);
    answer(&sent, Ok(vec![invite(1)]));
    open(&mut vcx);
    assert!(!shown(&mut vcx, "streamer-cover"));
    vcx.update(|_, cx| owncord_ui::streamer::set(true, cx));
    vcx.run_until_parked();
    assert!(shown(&mut vcx, "streamer-cover"));
    click(&mut vcx, "invite-copy-link");
    assert_eq!(clipboard(&mut vcx), Some(invite(1).link));
}

/// A window closed before the list came makes no link. A list that did not
/// come can be asked for again, and the window works without a link on top.
#[gpui::test]
fn a_closed_window_makes_no_link(cx: &mut TestAppContext) {
    let (_, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    hold(&models, &mut vcx, 70, &[Right::MANAGE_INVITES]);
    let wait = |vcx: &mut VisualTestContext| {
        vcx.executor().advance_clock(SETTLE);
        vcx.run_until_parked();
    };
    sent.invite_wait.set(SETTLE);
    open(&mut vcx);
    assert!(shown(&mut vcx, "invite-loading"));
    vcx.simulate_keystrokes("escape");
    wait(&mut vcx);
    assert_eq!(sent.invites.take(), [InviteCall::List]);

    sent.invite_wait.set(Duration::ZERO);
    answer(&sent, Err(ModerationError::Failed));
    open(&mut vcx);
    assert!(shown(&mut vcx, "invite-failed"));
    answer(&sent, Ok(Vec::new()));
    answer(&sent, Err(ModerationError::RateLimited));
    click(&mut vcx, "invite-retry");
    assert_eq!(
        sent.invites.take(),
        [InviteCall::List, InviteCall::List, WEEK]
    );
    assert!(shown(&mut vcx, "invite-empty") && shown(&mut vcx, "invite-create"));
}

/// A new link has the terms picked and is made once. Ending one takes a
/// second click in time; a refusal keeps the link, one that is gone goes.
#[gpui::test]
fn links_are_made_and_ended(cx: &mut TestAppContext) {
    let (_, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    hold(&models, &mut vcx, 70, &[Right::MANAGE_INVITES]);
    answer(&sent, Ok(vec![invite(1), by("fox", 2)]));
    open(&mut vcx);
    sent.invites.take();
    click(&mut vcx, "invite-expires");
    vcx.simulate_keystrokes("down enter");
    click(&mut vcx, "invite-max-uses");
    vcx.simulate_keystrokes("down down enter");
    answer(&sent, Ok(vec![by("", 5)]));
    sent.invite_wait.set(SETTLE);
    click(&mut vcx, "invite-create");
    click(&mut vcx, "invite-create");
    vcx.executor().advance_clock(SETTLE);
    vcx.run_until_parked();
    let made = InviteCall::Create {
        hours: 1,
        max_uses: 1,
    };
    assert_eq!(sent.invites.take(), [made]);
    let (new, old) = (bounds(&mut vcx, "invite-5"), bounds(&mut vcx, "invite-2"));
    assert!(new.bottom() <= old.top(), "the new one is on top");

    sent.invite_wait.set(Duration::ZERO);
    click(&mut vcx, "invite-revoke-2");
    vcx.executor().advance_clock(Duration::from_secs(5));
    vcx.run_until_parked();
    click(&mut vcx, "invite-revoke-2");
    assert!(
        sent.invites.borrow().is_empty(),
        "asked twice, too far apart"
    );
    answer(&sent, Err(ModerationError::Unconfirmed));
    click(&mut vcx, "invite-revoke-2");
    assert!(shown(&mut vcx, "invite-2"), "it may still work");
    answer(&sent, Err(ModerationError::Gone));
    click(&mut vcx, "invite-revoke-2");
    click(&mut vcx, "invite-revoke-2");
    assert!(!shown(&mut vcx, "invite-2"));
    let code = invite(2).code;
    let end = InviteCall::Revoke { id: 2, code };
    assert_eq!(sent.invites.take(), [end.clone(), end]);
}

/// Many links: those in view are built, and the wheel and Tab get to the last.
#[gpui::test]
fn many_links_build_the_rows_in_view(cx: &mut TestAppContext) {
    let (_, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    hold(&models, &mut vcx, 70, &[Right::MANAGE_INVITES]);
    answer(&sent, Ok((1..=200).map(|n| by("bear", n)).collect()));
    open(&mut vcx);
    let built = |vcx: &mut VisualTestContext| {
        let rows = (1..=200).filter(|n| vcx.debug_bounds(format!("invite-{n}").leak()).is_some());
        rows.collect::<Vec<_>>()
    };
    let rows = built(&mut vcx);
    assert!((5..30).contains(&rows.len()), "{rows:?}");
    let at = bounds(&mut vcx, format!("invite-{}", rows[0]).leak()).center();
    for _ in 0..90 {
        vcx.simulate_event(ScrollEvent {
            position: at,
            delta: ScrollDelta::Pixels(gpui::point(px(0.), px(-150.))),
            ..ScrollEvent::default()
        });
        vcx.run_until_parked();
    }
    let rows = built(&mut vcx);
    assert!(rows.contains(&200) && rows.len() < 30, "{rows:?}");
}
