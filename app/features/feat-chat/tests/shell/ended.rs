//! What a server's tab shows once its session stands still (UI-46): the
//! page of a session that ended, and the question about a changed
//! certificate.

use owncord_client::types::{
    AttemptId, ConnectionState, DeltaGroup, DeltaKind, Rev, TerminalReason, UserId,
};
use owncord_testserver::pending_cert;
use owncord_viewmodel::{ComeBack, OnConnect};

use super::*;

fn set(models: &Entity<ViewModels>, vcx: &mut VisualTestContext, state: &ConnectionState) {
    vcx.update(|_, cx| {
        let servers = models.read(cx).servers.clone();
        servers.update(cx, |s, cx| {
            if s.set_state(session(), state) {
                cx.notify();
            }
        });
    });
    vcx.run_until_parked();
}

fn end(models: &Entity<ViewModels>, vcx: &mut VisualTestContext, reason: TerminalReason) {
    set(models, vcx, &ConnectionState::Terminal(reason));
}

/// Enter down and up, which presses a focused button.
fn press_enter(vcx: &mut VisualTestContext) {
    let keystroke = gpui::Keystroke::parse("enter").unwrap();
    vcx.simulate_event(gpui::KeyDownEvent {
        keystroke: keystroke.clone(),
        is_held: false,
        prefer_character_input: false,
    });
    vcx.simulate_event(gpui::KeyUpEvent { keystroke });
    vcx.run_until_parked();
}

fn come_back(models: &Entity<ViewModels>, vcx: &mut VisualTestContext) -> Option<ComeBack> {
    vcx.update(|_, cx| {
        let navigator = models.read(cx).navigator.clone();
        navigator.update(cx, |n, _| {
            assert_eq!(n.take_on_connect(), None, "not before the session ended");
            // Only the wish hears that the session ended: the page stays.
            let mut after = n.clone();
            after.session_ended(session());
            let wish = after.take_on_connect();
            n.stay_away(session());
            wish.map(|w| match w {
                OnConnect::SignIn(to) => to,
                other => panic!("{other:?}"),
            })
        })
    })
}

/// Each end replaces the server's content, its main button has the focus,
/// and coming back names the server and the account.
#[gpui::test]
fn an_ended_session_shows_its_page_and_comes_back(cx: &mut TestAppContext) {
    let (_, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let user = UserId::new(1).unwrap();
    let key = vcx.update(|_, cx| {
        let servers = models.read(cx).servers.clone();
        servers.update(cx, |s, _| {
            s.set_user(session(), user);
            s.entry(session()).unwrap().key.clone()
        })
    });
    assert!(vcx.debug_bounds("ended-page").is_none());
    let newer = TerminalReason::EpochUnsupported {
        client: 2,
        server: 3,
        min: 3,
    };
    for reason in [
        TerminalReason::SessionReplaced,
        TerminalReason::AuthFailed,
        TerminalReason::SignInTimedOut,
        newer,
    ] {
        end(&models, &mut vcx, reason);
        bounds(&mut vcx, "ended-page");
        assert!(vcx.debug_bounds("ended-appeal").is_none());
        assert!(
            vcx.debug_bounds("user-identity").is_none(),
            "nothing of the server"
        );
        assert!(vcx.debug_bounds("toggle-members").is_none());
        press_enter(&mut vcx);
        assert_eq!(
            sent.server_calls.borrow_mut().pop().as_deref(),
            Some("close 3")
        );
        let back = ComeBack {
            server: key.clone(),
            user: Some(user),
        };
        assert_eq!(come_back(&models, &mut vcx), Some(back));
    }

    click(&mut vcx, "ended-main");
    click(&mut vcx, "ended-close");
    assert_eq!(
        sent.server_calls.borrow().as_slice(),
        ["close 3", "close 3"]
    );
    assert_eq!(come_back(&models, &mut vcx), None, "only closed");
}

/// A ban offers no way back: it says whom to ask, removing the server asks
/// first, and the main button closes the tab.
#[gpui::test]
fn a_ban_removes_the_server_only_after_asking(cx: &mut TestAppContext) {
    let (_, sent, mut vcx, models) = open_with_models(cx, size(px(940.), px(600.)));
    end(&models, &mut vcx, TerminalReason::Banned);
    bounds(&mut vcx, "ended-appeal");
    click(&mut vcx, "ended-remove");
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert!(
        sent.server_calls.borrow().is_empty(),
        "Escape keeps the server"
    );
    click(&mut vcx, "ended-remove");
    click(&mut vcx, "remove-server-confirm");
    click(&mut vcx, "ended-main");
    assert_eq!(
        sent.server_calls.borrow().as_slice(),
        ["remove 3", "close 3"]
    );
    assert_eq!(come_back(&models, &mut vcx), None);
}

fn set_settings(models: &Entity<ViewModels>, vcx: &mut VisualTestContext, open: bool) {
    vcx.update(|_, cx| {
        let navigator = models.read(cx).navigator.clone();
        navigator.update(cx, |n, cx| {
            if open {
                n.open_settings(owncord_viewmodel::SettingsTab::ALL[0]);
            } else {
                n.close_settings();
            }
            cx.notify();
        });
    });
    vcx.run_until_parked();
}

/// What comes up by itself waits under the settings window and under an
/// open dialog, and is there once they close.
#[gpui::test]
fn what_stands_still_waits_until_it_is_uncovered(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let card = |vcx: &mut VisualTestContext| vcx.read_entity(&shell, |s, _| s.certificate_card());
    let paused = ConnectionState::Paused(pending_cert("chat.example:443", "BB", Some("AA")));
    set_settings(&models, &mut vcx, true);
    set(&models, &mut vcx, &paused);
    assert!(card(&mut vcx).is_none());
    set_settings(&models, &mut vcx, false);
    assert!(card(&mut vcx).is_some());

    end(&models, &mut vcx, TerminalReason::Banned);
    assert!(card(&mut vcx).is_none(), "the session is over");
    click(&mut vcx, "ended-remove");
    end(&models, &mut vcx, TerminalReason::AuthFailed);
    set(&models, &mut vcx, &paused);
    assert!(card(&mut vcx).is_none(), "the dialog goes first");
    end(&models, &mut vcx, TerminalReason::AuthFailed);
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    press_enter(&mut vcx);
    assert_eq!(
        sent.server_calls.borrow().as_slice(),
        ["close 3"],
        "the page has it"
    );
}

/// The question about one server's certificate leaves the tabs in use: its
/// owner may be a chat in another one. It goes with its server and is back
/// with it.
#[gpui::test]
fn the_certificate_question_leaves_the_other_tabs_in_use(cx: &mut TestAppContext) {
    let (shell, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let other = SessionId::new(100).unwrap();
    let servers = vcx.read_entity(&models, |m, _| m.servers.clone());
    vcx.update(|_, cx| {
        servers.update(cx, |s, cx| {
            s.signed_in("other", "Other", other);
            s.activate(session());
            cx.notify();
        });
    });
    let paused = ConnectionState::Paused(pending_cert("chat.example:443", "BB", Some("AA")));
    set(&models, &mut vcx, &paused);
    let asked = |vcx: &mut VisualTestContext| {
        vcx.read_entity(&shell, |s, _| s.certificate_card().is_some())
    };
    let shown = |vcx: &mut VisualTestContext| {
        vcx.read_entity(&models, |m, cx| m.navigator.read(cx).session())
    };
    assert!(asked(&mut vcx));
    click(&mut vcx, "server-tab-1");
    assert_eq!(shown(&mut vcx), Some(other));
    assert!(!asked(&mut vcx));
    click(&mut vcx, "server-tab-0");
    assert_eq!(shown(&mut vcx), Some(session()));
    assert!(asked(&mut vcx));
}

/// A changed certificate is asked about over the server. It came up by
/// itself, so what the user was typing does not answer it. Accepting it
/// (with the box ticked) trusts exactly the one shown; the question comes
/// back for another one, and Disconnect closes the server's session.
#[gpui::test]
fn a_changed_certificate_waits_for_an_answer(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let paused = |fp| ConnectionState::Paused(pending_cert("chat.example:443", fp, Some("AA")));
    let card = |vcx: &mut VisualTestContext| vcx.read_entity(&shell, |s, _| s.certificate_card());
    set(&models, &mut vcx, &paused("BB"));
    let shown = card(&mut vcx).unwrap();
    press_enter(&mut vcx);
    vcx.simulate_keystrokes("space escape");
    vcx.run_until_parked();
    assert!(card(&mut vcx).is_some(), "no key answers it");
    assert!(sent.server_calls.borrow().is_empty());
    // Once no key can be meant for what was there before.
    vcx.executor().advance_clock(owncord_ui::dialog::SETTLE);
    vcx.update(|w, cx| {
        shown.update(cx, |c, cx| {
            c.accept(w, cx);
            c.set_checked(true, cx);
        });
    });
    vcx.run_until_parked();
    assert!(
        sent.server_calls.borrow().is_empty(),
        "the box was not ticked yet"
    );
    vcx.update(|w, cx| shown.update(cx, |c, cx| c.accept(w, cx)));
    vcx.run_until_parked();
    assert_eq!(sent.server_calls.borrow().as_slice(), ["trust 3 BB"]);
    assert!(card(&mut vcx).is_none());
    vcx.simulate_input("hi");
    assert_eq!(
        composer_text(&shell, &mut vcx),
        "hi",
        "the composer is back"
    );

    set(&models, &mut vcx, &paused("CC"));
    assert!(card(&mut vcx).is_some());
    let attempt = AttemptId(2);
    set(
        &models,
        &mut vcx,
        &ConnectionState::Connected {
            attempt,
            restart_at: None,
        },
    );
    assert!(card(&mut vcx).is_none(), "the session went on");

    set(&models, &mut vcx, &paused("DD"));
    let shown = card(&mut vcx).unwrap();
    vcx.update(|w, cx| shown.update(cx, |c, cx| c.reject(w, cx)));
    vcx.run_until_parked();
    assert!(card(&mut vcx).is_none());
    assert_eq!(
        sent.server_calls.borrow().as_slice(),
        ["trust 3 BB", "close 3"]
    );
}

/// A tab the launch opened with what was kept (UI-151, D-563): the channels
/// show without a word about the connection until the first dial takes long.
/// A sign-in the server refuses then changes nothing while another one takes
/// its place, also after its session is gone: no page, and the bar stays.
#[gpui::test]
fn a_launched_server_connects_without_looking_broken(cx: &mut TestAppContext) {
    let (shell, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let placeholder = |vcx: &mut VisualTestContext| {
        vcx.read_entity(&shell, |s, cx| s.composer().placeholder(cx).to_string())
    };
    let online = placeholder(&mut vcx);
    let list = |vcx: &mut VisualTestContext, change: fn(&mut owncord_viewmodel::ServerList)| {
        vcx.update(|_, cx| {
            let servers = models.read(cx).servers.clone();
            servers.update(cx, |s, cx| {
                change(s);
                cx.notify();
            });
        });
        vcx.run_until_parked();
    };
    // The same tab as the launch makes it, with nobody asked yet.
    list(&mut vcx, |s| {
        let e = s.entry(session()).unwrap().clone();
        s.signed_in(&e.key, &e.name, SessionId::new(9).unwrap());
        s.signed_in(&e.key, &e.name, session());
        s.wait_for(session());
    });
    let attempt = AttemptId(1);
    set(&models, &mut vcx, &ConnectionState::Connecting { attempt });
    assert!(vcx.debug_bounds("offline-banner").is_none());
    assert_eq!(placeholder(&mut vcx), online);
    list(&mut vcx, |s| assert!(s.waits_long(session())));
    assert!(vcx.debug_bounds("offline-banner").is_some());
    assert_ne!(placeholder(&mut vcx), online);

    end(&models, &mut vcx, TerminalReason::AuthFailed);
    for gone in [false, true] {
        if gone {
            vcx.update(|_, cx| {
                let over = DeltaGroup::new(session(), Rev(99), vec![DeltaKind::SessionEnded]);
                models.update(cx, |m, cx| m.apply_group(over, cx));
            });
            set(&models, &mut vcx, &ConnectionState::Closed);
        }
        assert!(vcx.debug_bounds("ended-page").is_none(), "gone: {gone}");
        bounds(&mut vcx, "offline-banner");
        bounds(&mut vcx, "toggle-members");
        let shown = vcx.read_entity(&models, |m, cx| m.navigator.read(cx).session());
        assert_eq!(shown, Some(session()));
    }
    list(&mut vcx, |s| assert!(s.not_replaced(session()).is_some()));
}
