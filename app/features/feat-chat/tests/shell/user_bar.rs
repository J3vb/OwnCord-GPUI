//! Log out, the user bar and server link cards.

use gpui::Modifiers;

use super::server_menu::pick_in_tab_menu;
use super::*;

/// Picks Log out in the menu of the only server tab; its row follows Mark
/// as read, Copy address and Close tab.
pub(crate) fn ask_to_log_out(vcx: &mut VisualTestContext) {
    pick_in_tab_menu(vcx, "server-tab-0", 4);
}

/// UI-17: Log out in the server tab's menu asks first, with Cancel
/// focused; Cancel and Escape both cancel; only the red button logs out,
/// once.
#[gpui::test]
fn log_out_asks_first_with_cancel_focused(cx: &mut TestAppContext) {
    use owncord_client::types::UserId;

    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    vcx.update(|_, cx| {
        models.update(cx, |m, cx| {
            m.servers
                .update(cx, |s, _| s.set_user(session(), UserId::new(1).unwrap()));
        });
    });
    let click = |vcx: &mut VisualTestContext, name: &'static str| {
        let b = bounds(vcx, name);
        vcx.simulate_click(b.center(), gpui::Modifiers::none());
        vcx.run_until_parked();
    };
    let ask = |vcx: &mut VisualTestContext| {
        ask_to_log_out(vcx);
        bounds(vcx, "log-out-confirm");
    };
    let depth =
        |vcx: &mut VisualTestContext| usize::from(vcx.debug_bounds("log-out-confirm").is_some());

    ask(&mut vcx);
    let focused = vcx.update(|w, cx| shell.read(cx).confirm_cancel_focused(w, cx));
    assert_eq!(focused, Some(true), "Cancel has the focus");
    click(&mut vcx, "log-out-cancel");
    assert_eq!(depth(&mut vcx), 0);
    assert!(sent.log_outs.borrow().is_empty());

    ask(&mut vcx);
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert_eq!(depth(&mut vcx), 0);
    assert!(sent.log_outs.borrow().is_empty());

    ask(&mut vcx);
    click(&mut vcx, "log-out-confirm");
    assert_eq!(depth(&mut vcx), 0);
    assert_eq!(sent.log_outs.borrow().as_slice(), &[session()]);

    // A dialog about a session that ended closes with it.
    ask(&mut vcx);
    vcx.update(|_, cx| {
        models.update(cx, |m, cx| {
            m.servers.update(cx, |s, cx| {
                s.session_ended(session());
                cx.notify();
            });
        });
    });
    vcx.run_until_parked();
    assert_eq!(depth(&mut vcx), 0);
}

/// Closing the dialog gives the focus to the composer (the menu click
/// took it away), so typing and the shell's keys work again.
#[gpui::test]
fn the_focus_comes_back_after_the_log_out_dialog(cx: &mut TestAppContext) {
    let (shell, _, mut vcx, _) = open_with_models(cx, size(px(1280.), px(720.)));
    let focused = |vcx: &mut VisualTestContext| {
        vcx.update(|w, cx| shell.read(cx).composer().is_focused(w, cx))
    };
    assert!(focused(&mut vcx), "a fresh session focuses the composer");
    ask_to_log_out(&mut vcx);
    bounds(&mut vcx, "log-out-confirm");
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert!(focused(&mut vcx));
}

/// The user bar's gear opens the settings window.
#[gpui::test]
fn the_user_bar_gear_opens_settings(cx: &mut TestAppContext) {
    let (_, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let b = bounds(&mut vcx, "user-settings");
    vcx.simulate_click(b.center(), gpui::Modifiers::none());
    vcx.run_until_parked();
    let open = vcx.update(|_, cx| models.read(cx).navigator.read(cx).settings());
    assert!(open.is_some());
}

/// The status menu's Edit Profile opens Settings on Account (UI-16).
#[gpui::test]
fn edit_profile_in_the_status_menu_opens_account(cx: &mut TestAppContext) {
    let (_, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    for name in ["user-identity", "edit-profile"] {
        let b = bounds(&mut vcx, name);
        vcx.simulate_click(b.center(), gpui::Modifiers::none());
        vcx.run_until_parked();
    }
    assert!(vcx.debug_bounds("status-menu").is_none());
    let open = vcx.update(|_, cx| models.read(cx).navigator.read(cx).settings());
    assert_eq!(open, Some(owncord_viewmodel::SettingsTab::Account));
}

/// Link previews the server built show under their message once the server
/// says it builds them (UI-20): a page card and a YouTube card; a server
/// that stops building them shows none.
#[gpui::test]
fn server_link_cards_show_under_their_message(cx: &mut TestAppContext) {
    use std::sync::Arc;

    use owncord_client::types::{
        DeltaGroup, DeltaKind, ImageHash, LinkCards, LinkPreview, LinkPreviewImage, Rev,
        ServerPolicies,
    };

    let (_, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let mut texts = vec!["hello"; 12];
    texts.push("look https://blog.example.org/a and https://youtu.be/abc123");
    let rows = fixtures::messages_with(fixtures::GENERAL, &texts);
    let mut row = (*rows[12]).clone();
    let card = |url: &str, title: &str| LinkPreview {
        url: url.into(),
        title: Some(title.into()),
        description: None,
        site_name: None,
        image: Some(LinkPreviewImage {
            hash: ImageHash::parse(&"c".repeat(64)).unwrap(),
            width: 640,
            height: 360,
        }),
    };
    row.link_cards = LinkCards {
        version: Arc::from("t"),
        cards: Arc::new([
            card("https://blog.example.org/a", "A post"),
            card("https://youtu.be/abc123", "A video"),
        ]),
    };
    let policies = |on: bool| {
        let mut p = ServerPolicies::default();
        p.link_cards = on;
        DeltaKind::PoliciesChanged {
            policies: Arc::new(p),
        }
    };
    let apply = |vcx: &mut VisualTestContext, rev: u64, deltas: Vec<DeltaKind>| {
        vcx.update(|_, cx| {
            models.update(cx, |m, cx| {
                m.apply_group(DeltaGroup::new(session(), Rev(rev), deltas), cx);
            });
        });
        vcx.run_until_parked();
    };
    apply(
        &mut vcx,
        2,
        vec![DeltaKind::MessagesAppended {
            window: WindowKey(ch(fixtures::GENERAL)),
            rows: vec![Arc::new(row)],
        }],
    );
    assert!(
        vcx.debug_bounds("link-card-12-0").is_none(),
        "no cards before the server says it builds them"
    );
    let plain = bounds(&mut vcx, "message-row-12").size.height;
    apply(&mut vcx, 3, vec![policies(true)]);
    let card = bounds(&mut vcx, "link-card-12-0");
    let with_cards = bounds(&mut vcx, "message-row-12");
    assert!(with_cards.size.height > plain, "the row is measured again");
    assert!(
        with_cards.contains(&card.origin),
        "the card is inside its row"
    );
    assert!(vcx.debug_bounds("video-link-play-12-1").is_some());
    apply(&mut vcx, 4, vec![policies(false)]);
    assert!(vcx.debug_bounds("link-card-12-0").is_none());
}

/// A session with no saved server key still shows its server's cards: a
/// link that needs consent (here one whose card holds only an image) is
/// skipped on its own, not with every embed after it.
#[gpui::test]
fn a_session_without_a_server_key_keeps_its_server_cards(cx: &mut TestAppContext) {
    use std::sync::Arc;

    use owncord_client::types::{
        DeltaGroup, DeltaKind, ImageHash, LinkCards, LinkPreview, LinkPreviewImage, Rev,
        ServerPolicies,
    };

    let (_, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let mut texts = vec!["hello"; 12];
    texts.push("see https://pics.example/p and https://blog.example.org/a");
    let rows = fixtures::messages_with(fixtures::GENERAL, &texts);
    let mut row = (*rows[12]).clone();
    let image = Some(LinkPreviewImage {
        hash: ImageHash::parse(&"c".repeat(64)).unwrap(),
        width: 640,
        height: 360,
    });
    row.link_cards = LinkCards {
        version: Arc::from("t"),
        cards: Arc::new([
            LinkPreview {
                url: "https://pics.example/p".into(),
                title: None,
                description: None,
                site_name: None,
                image: image.clone(),
            },
            LinkPreview {
                url: "https://blog.example.org/a".into(),
                title: Some("A post".into()),
                description: None,
                site_name: None,
                image,
            },
        ]),
    };
    let mut policies = ServerPolicies::default();
    policies.link_cards = true;
    vcx.update(|_, cx| {
        let servers = models.read(cx).servers.clone();
        servers.update(cx, |s, cx| {
            s.session_ended(session());
            cx.notify();
        });
        models.update(cx, |m, cx| {
            m.apply_group(
                DeltaGroup::new(
                    session(),
                    Rev(2),
                    vec![
                        DeltaKind::PoliciesChanged {
                            policies: Arc::new(policies),
                        },
                        DeltaKind::MessagesAppended {
                            window: WindowKey(ch(fixtures::GENERAL)),
                            rows: vec![Arc::new(row)],
                        },
                    ],
                ),
                cx,
            );
        });
    });
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("message-row-12").is_some());
    assert!(vcx.debug_bounds("external-load-12-0").is_none(), "no key");
    assert!(
        vcx.debug_bounds("link-card-12-1").is_some(),
        "the server card still shows"
    );
}

/// Whether hovering over `name` shows a name whole.
fn says_the_whole_name(vcx: &mut VisualTestContext, name: &'static str) -> bool {
    vcx.simulate_mouse_move(gpui::point(px(640.), px(300.)), None, Modifiers::none());
    vcx.run_until_parked();
    hover(vcx, name);
    let clock = vcx.executor();
    clock.advance_clock(std::time::Duration::from_secs(1));
    vcx.run_until_parked();
    vcx.debug_bounds("whole-name").is_some()
}

/// The user bar follows the own name; one that does not fit shows whole on
/// hover.
#[gpui::test]
fn the_user_bar_follows_the_own_name_and_says_a_cut_one(cx: &mut TestAppContext) {
    use owncord_client::types::{DeltaGroup, DeltaKind, MemberRow, Rev, UserId};

    let (_, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    assert!(!says_the_whole_name(&mut vcx, "user-identity"));
    let call = |vcx: &mut VisualTestContext, rev, name: &str| {
        let row = MemberRow::new(UserId::new(1).unwrap(), "owl").with_display_name(Some(name));
        vcx.update(|_, cx| {
            let kinds = vec![DeltaKind::MemberChanged {
                row: std::sync::Arc::new(row),
            }];
            models.update(cx, |m, cx| {
                m.apply_group(DeltaGroup::new(session(), Rev(rev), kinds), cx);
            });
        });
        vcx.run_until_parked();
    };
    call(&mut vcx, 2, "Owl of the northern lights");
    assert!(says_the_whole_name(&mut vcx, "user-identity"));

    // Up to the letter: the name is measured as it is drawn.
    let mut cut = Vec::new();
    for letters in 8..20 {
        let name = "n".repeat(letters);
        call(&mut vcx, letters as u64, &name);
        let room = bounds(&mut vcx, "own-name").size.width;
        let wide = vcx.update(|window, cx| {
            let size = owncord_ui::Theme::of(cx).text.sm;
            owncord_ui::name_width(&name.into(), size, gpui::FontWeight::SEMIBOLD, window)
        });
        let says = says_the_whole_name(&mut vcx, "user-identity");
        assert_eq!(says, wide > room, "{letters}: {wide} in {room}");
        cut.push(says);
    }
    assert!(cut.contains(&true) && cut.contains(&false), "{cut:?}");
}

/// A server tab whose name does not fit shows it whole on hover; one that
/// fits says nothing.
#[gpui::test]
fn a_cut_server_tab_says_the_whole_name(cx: &mut TestAppContext) {
    let (_, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let servers = vcx.read_entity(&models, |m, _| m.servers.clone());
    vcx.update(|_, cx| {
        servers.update(cx, |s, cx| {
            let long = "The society of patient bird watchers";
            let own = s.active().unwrap().key.to_string();
            s.rename(&own, "Friends");
            s.signed_in("birds:8443", long, SessionId::new(100).unwrap());
            s.activate(session());
            cx.notify();
        });
    });
    vcx.run_until_parked();
    assert!(!says_the_whole_name(&mut vcx, "server-tab-0"));
    assert!(says_the_whole_name(&mut vcx, "server-tab-1"));
}
