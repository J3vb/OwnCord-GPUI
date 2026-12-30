//! Voice channels and the call controls.

use super::*;

impl Chat {
    pub(super) fn voice(&self, ask: VoiceAsk) {
        self.0.voice.borrow_mut().push(ask);
    }
}

/// A voice channel's row asks to join it once; a click on the channel the
/// call is already in (or joining) asks nothing.
#[gpui::test]
fn a_voice_channel_click_joins_it_once(cx: &mut TestAppContext) {
    use owncord_client::types::CallStatus;
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let lounge = ch(fixtures::LOUNGE);
    vcx.update(|_, cx| shell.update(cx, |s, cx| s.click_voice_channel(lounge, cx)));
    assert_eq!(
        sent.voice.borrow().as_slice(),
        [VoiceAsk::Join(session(), lounge)]
    );
    // The client reports the join under way: a second click is a no-op.
    vcx.update(|_, cx| {
        models.update(cx, |m, cx| {
            m.set_call_status(
                CallStatus::Joining {
                    session: session(),
                    channel: lounge,
                    moved: false,
                    resumes: Default::default(),
                },
                std::time::Instant::now(),
                cx,
            );
        });
        shell.update(cx, |s, cx| s.click_voice_channel(lounge, cx));
    });
    assert_eq!(sent.voice.borrow().len(), 1, "{:?}", sent.voice.borrow());
    // Another voice channel moves the call.
    let game = ch(11);
    vcx.update(|_, cx| shell.update(cx, |s, cx| s.click_voice_channel(game, cx)));
    assert_eq!(
        sent.voice.borrow().last(),
        Some(&VoiceAsk::Join(session(), game))
    );
}

/// During a timeout the server takes no join: the click says until when and
/// asks nothing.
#[gpui::test]
fn a_voice_channel_click_during_a_timeout_says_until_when(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let click = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            owncord_ui::toast::clear(cx);
            shell.update(cx, |s, cx| {
                s.click_voice_channel(ch(fixtures::LOUNGE), cx);
            });
            owncord_ui::toast::shown(cx).pop().map(|t| t.message)
        })
    };
    let year_2100 = 4_102_444_800_000;
    posting(&models, &mut vcx, 50, (false, false), Some(year_2100));
    let said = click(&mut vcx).unwrap();
    assert!(said.starts_with("You can't join voice until "), "{said}");
    assert!(sent.voice.borrow().is_empty());
    posting(&models, &mut vcx, 51, (true, true), None);
    assert_eq!(click(&mut vcx), None);
    assert_eq!(sent.voice.borrow().len(), 1);
}

/// UI-74: a camera icon on a person whose camera is on, and a red LIVE on
/// the channel in which someone shares their screen; both go when they stop.
#[gpui::test]
fn people_in_voice_show_their_camera_and_live(cx: &mut TestAppContext) {
    use owncord_client::types::{DeltaGroup, DeltaKind, Rev, RosterCounts, VoiceStateRow};
    let (_shell, _sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let roster = |vcx: &mut VisualTestContext, rev, camera, screenshare| {
        let row = VoiceStateRow {
            channel_id: ch(fixtures::LOUNGE),
            user_id: owncord_client::types::UserId::new(2).unwrap(),
            muted: false,
            deafened: false,
            server_muted: false,
            server_deafened: false,
            camera,
            screenshare,
        };
        let kinds = vec![DeltaKind::VoiceRosterChanged {
            roster: vec![row].into(),
            counts: RosterCounts::default(),
        }];
        let group = DeltaGroup::new(session(), Rev(rev), kinds);
        vcx.update(|_, cx| models.update(cx, |m, cx| m.apply_group(group, cx)));
        vcx.run_until_parked();
    };
    assert!(vcx.debug_bounds("participant-camera").is_none());
    assert!(vcx.debug_bounds("live-badge").is_none());
    roster(&mut vcx, 50, true, true);
    let camera = bounds(&mut vcx, "participant-camera");
    assert!(bounds(&mut vcx, "live-badge").bottom() <= camera.top());
    roster(&mut vcx, 51, false, false);
    assert!(vcx.debug_bounds("participant-camera").is_none());
    assert!(vcx.debug_bounds("live-badge").is_none());
}

/// UI-11: the panel shows only in a call, with the secured chip and the
/// timer; the red button leaves. The unbuilt buttons ask nothing.
#[gpui::test]
fn the_voice_panel_shows_the_call_and_leaves_it(cx: &mut TestAppContext) {
    let (_shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    assert!(
        vcx.debug_bounds("voice-panel").is_none(),
        "no call, no panel"
    );
    vcx.update(|_, cx| {
        fixtures::call(&models, session(), std::time::Duration::from_secs(761), cx);
    });
    vcx.run_until_parked();
    let panel = bounds(&mut vcx, "voice-panel");
    let bar = bounds(&mut vcx, "user-bar");
    assert!(
        panel.bottom() <= bar.top() + px(1.),
        "{panel:?} above {bar:?}"
    );
    bounds(&mut vcx, "voice-secured");
    bounds(&mut vcx, "voice-timer");
    // Also before the first measurement, with a dash for the ping.
    bounds(&mut vcx, "voice-ping");
    for name in ["voice-camera", "voice-screen", "voice-music"] {
        let button = vcx.debug_bounds(name);
        assert!(button.is_none(), "no {name} without calls with video");
    }
    click(&mut vcx, "voice-leave");
    assert_eq!(sent.voice.borrow().as_slice(), [VoiceAsk::Leave(session())]);
}

/// UI-11: the panel names the call's server once the user is signed in to
/// another, also when that happens during the call.
#[gpui::test]
fn the_voice_panel_names_the_server_when_there_are_more(cx: &mut TestAppContext) {
    let (_shell, _sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    vcx.update(|_, cx| {
        fixtures::call(&models, session(), std::time::Duration::from_secs(761), cx);
    });
    vcx.run_until_parked();
    let before = bounds(&mut vcx, "voice-panel");
    assert!(vcx.debug_bounds("call-server").is_none(), "one server");
    vcx.update(|_, cx| {
        let servers = models.read(cx).servers.clone();
        servers.update(cx, |s, cx| {
            s.signed_in("club:8443", "Book club", SessionId::new(2).unwrap());
            cx.notify();
        });
    });
    vcx.run_until_parked();
    let line = bounds(&mut vcx, "call-server");
    let after = bounds(&mut vcx, "voice-panel");
    assert!(after.size.height > before.size.height);
    assert!(line.top() > bounds(&mut vcx, "voice-timer").bottom());
    assert!(line.right() <= after.right() && line.bottom() < after.bottom());
}

/// UI-10: below 900 px a held call is a strip in the bottom bar, between
/// the user bar and Direct; widening brings the panel back.
#[gpui::test]
fn the_narrow_layout_keeps_the_call_in_the_bottom_bar(cx: &mut TestAppContext) {
    let (_shell, sent, mut vcx, models) = open_with_models(cx, size(px(640.), px(480.)));
    assert!(vcx.debug_bounds("voice-strip").is_none(), "no call");
    vcx.update(|_, cx| {
        fixtures::call(&models, session(), std::time::Duration::from_secs(761), cx);
    });
    vcx.run_until_parked();
    let strip = bounds(&mut vcx, "voice-strip");
    let bar = bounds(&mut vcx, "user-bar");
    assert!(strip.left() >= bar.right(), "{strip:?} beside {bar:?}");
    assert!(strip.right() <= px(640.), "{strip:?} fits");
    bounds(&mut vcx, "voice-strip-secured");
    bounds(&mut vcx, "voice-strip-timer");
    click(&mut vcx, "voice-strip-leave");
    assert_eq!(sent.voice.borrow().as_slice(), [VoiceAsk::Leave(session())]);

    vcx.simulate_resize(size(px(1280.), px(720.)));
    vcx.run_until_parked();
    vcx.update(|w, _| w.refresh());
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("voice-strip").is_none());
    bounds(&mut vcx, "voice-panel");
}

/// UI-58: the top bar shows the ping once the call measured one.
#[gpui::test]
fn the_top_bar_shows_the_ping_of_a_call(cx: &mut TestAppContext) {
    let (_shell, _sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    vcx.update(|_, cx| {
        fixtures::call(&models, session(), std::time::Duration::from_secs(5), cx);
    });
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("call-ping").is_none(), "not measured yet");
    vcx.update(|_, cx| {
        let mut status = models.read(cx).voice.read(cx).status().clone();
        if let CallStatus::Held { media, .. } = &mut status {
            media.rtt_ms = Some(24);
        }
        models.update(cx, |m, cx| {
            m.set_call_status(status, std::time::Instant::now(), cx);
        });
    });
    vcx.run_until_parked();
    let ping = bounds(&mut vcx, "call-ping");
    let members = bounds(&mut vcx, "toggle-members");
    assert!(ping.right() < members.left(), "{ping:?} before {members:?}");
}

/// UI-57: a right click on someone in voice opens their volume: the slider
/// sets it, the switch mutes them here and keeps it, Reset goes back.
#[gpui::test]
fn the_volume_menu_turns_a_person_up_down_and_off(cx: &mut TestAppContext) {
    let (_shell, sent, mut vcx, _models) = open_with_models(cx, size(px(1280.), px(720.)));
    let user = owncord_client::types::UserId::new(2).unwrap();
    let sound = |percent, muted| owncord_client::PeerSound {
        volume: owncord_client::types::PeerVolume::new(percent),
        muted,
    };
    let row = bounds(&mut vcx, "participant-2");
    let right_click = |vcx: &mut VisualTestContext| {
        vcx.simulate_mouse_down(row.center(), MouseButton::Right, Modifiers::default());
        vcx.simulate_mouse_up(row.center(), MouseButton::Right, Modifiers::default());
        vcx.run_until_parked();
    };
    let marks = |vcx: &mut VisualTestContext| vcx.debug_bounds("participant-mark");
    right_click(&mut vcx);
    let slider = bounds(&mut vcx, "volume-slider");
    vcx.simulate_click(
        gpui::point(slider.left() + slider.size.width * 0.7, slider.center().y),
        Modifiers::default(),
    );
    vcx.run_until_parked();
    assert_eq!(
        sent.peer_sounds.borrow().get(&user),
        Some(&sound(140, false))
    );
    click(&mut vcx, "volume-mute");
    assert_eq!(
        sent.peer_sounds.borrow().get(&user),
        Some(&sound(140, true))
    );
    assert!(marks(&mut vcx).is_some(), "marked on the row");
    click(&mut vcx, "volume-reset");
    assert_eq!(
        sent.peer_sounds.borrow().get(&user),
        Some(&sound(100, false))
    );
    assert!(marks(&mut vcx).is_none());
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("volume-menu").is_none());
}

/// In a low window the volume menu stays inside it, and scrolls.
#[gpui::test]
fn the_volume_menu_fits_a_low_window(cx: &mut TestAppContext) {
    let (_shell, _sent, mut vcx, _models) = open_with_models(cx, size(px(1280.), px(720.)));
    let row = bounds(&mut vcx, "participant-2").center();
    vcx.simulate_mouse_down(row, MouseButton::Right, Modifiers::default());
    vcx.simulate_mouse_up(row, MouseButton::Right, Modifiers::default());
    vcx.run_until_parked();
    let whole = bounds(&mut vcx, "volume-menu").size.height;
    let low = whole - px(40.);
    vcx.simulate_resize(size(px(1280.), low));
    vcx.run_until_parked();
    let menu = bounds(&mut vcx, "volume-menu");
    assert!(menu.top() >= px(0.) && menu.bottom() <= low, "{menu:?}");
    let before = bounds(&mut vcx, "volume-mute");
    vcx.simulate_event(gpui::ScrollEvent {
        position: menu.center(),
        delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(-500.))),
        ..Default::default()
    });
    vcx.run_until_parked();
    let after = bounds(&mut vcx, "volume-mute");
    assert!(after.top() < before.top(), "{before:?} {after:?}");
    assert!(after.bottom() <= menu.bottom(), "{after:?} in {menu:?}");
}

/// The user's own picture has a ring while they are heard.
#[gpui::test]
fn the_user_bar_shows_that_the_user_is_heard(cx: &mut TestAppContext) {
    let (_shell, _sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    assert!(vcx.debug_bounds("own-speaking").is_none());
    vcx.update(|_, cx| {
        fixtures::call(&models, session(), std::time::Duration::from_secs(5), cx);
    });
    vcx.run_until_parked();
    let ring = bounds(&mut vcx, "own-speaking");
    let bar = bounds(&mut vcx, "user-bar");
    assert!(bar.contains(&ring.center()), "{ring:?} in {bar:?}");
    vcx.update(|_, cx| {
        let mut status = models.read(cx).voice.read(cx).status().clone();
        if let CallStatus::Held { media, .. } = &mut status {
            media.own_speaking = false;
        }
        models.update(cx, |m, cx| {
            m.set_call_status(status, std::time::Instant::now(), cx);
        });
    });
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("own-speaking").is_none());
}

/// UI-59: a refused join asks for the channel's password; a wrong one is
/// said in the dialog, the right one closes it, and so does Escape.
#[gpui::test]
fn a_voice_channel_with_a_password_asks_for_it(cx: &mut TestAppContext) {
    use owncord_client::types::WsErrorCode;
    let (_shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let lounge = ch(fixtures::LOUNGE);
    let refuse = |vcx: &mut VisualTestContext, code| {
        let said = vcx.update(|_, cx| {
            models.read(cx).voice.clone().update(cx, |v, cx| {
                cx.notify();
                v.join_refused(session(), lounge, code)
            })
        });
        vcx.run_until_parked();
        said
    };
    assert!(
        !refuse(&mut vcx, Some(WsErrorCode::ChannelFull)),
        "not about a password"
    );
    assert!(vcx.debug_bounds("voice-password").is_none());

    assert!(refuse(&mut vcx, Some(WsErrorCode::PasswordRequired)));
    assert!(vcx.debug_bounds("voice-password").is_some());
    vcx.simulate_keystrokes("enter");
    assert!(
        sent.password_joins.borrow().is_empty(),
        "nothing typed, nothing sent"
    );
    vcx.simulate_input("guess");
    vcx.simulate_keystrokes("enter enter");
    assert_eq!(
        *sent.password_joins.borrow(),
        [(lounge, "guess".to_owned())],
        "once"
    );
    for code in [
        Some(WsErrorCode::WrongPassword),
        Some(WsErrorCode::RateLimited),
        None,
    ] {
        assert!(refuse(&mut vcx, code), "{code:?}");
        assert!(vcx.debug_bounds("voice-password-error").is_some());
        click(&mut vcx, "voice-password-confirm");
        assert!(vcx.debug_bounds("voice-password-error").is_none());
    }
    assert_eq!(sent.password_joins.borrow().len(), 4);
    vcx.update(|_, cx| {
        fixtures::call(&models, session(), std::time::Duration::ZERO, cx);
    });
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("voice-password").is_none(), "joined");

    // Closed with nothing sent, there is nothing to take back.
    for (typed, keys) in [("", "escape"), ("guess", "enter escape")] {
        assert!(refuse(&mut vcx, Some(WsErrorCode::PasswordRequired)));
        assert!(vcx.debug_bounds("voice-password").is_some());
        assert_eq!(*sent.voice.borrow(), []);
        vcx.simulate_input(typed);
        vcx.simulate_keystrokes(keys);
        vcx.run_until_parked();
        assert!(vcx.debug_bounds("voice-password").is_none());
    }
    let taken_back = VoiceAsk::CancelJoin(session(), lounge);
    assert_eq!(*sent.voice.borrow(), [taken_back]);
    assert!(
        refuse(&mut vcx, Some(WsErrorCode::WrongPassword)),
        "late answer"
    );
    assert!(vcx.debug_bounds("voice-password").is_none(), "stays closed");
}

/// UI-14: the mic and deafen buttons send their controls; deafen also
/// mutes, and undeafen brings back the mute state from before (D-59).
#[gpui::test]
fn the_user_bar_mutes_and_deafens(cx: &mut TestAppContext) {
    use VoiceControl::{Deafen, Mute};
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let start = std::time::Instant::now();
    vcx.update(|_, cx| shell.update(cx, |s, _| s.set_clock(move || start)));
    let controls = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let c = models.read(cx).voice.read(cx).controls();
            (c.muted(), c.deafened())
        })
    };
    let start = std::time::Instant::now();
    vcx.update(|_, cx| shell.update(cx, |s, _| s.set_clock(move || start)));
    click(&mut vcx, "user-mute");
    assert_eq!(controls(&mut vcx), (true, false));
    click(&mut vcx, "user-mute");
    assert_eq!(controls(&mut vcx), (false, false));
    // Two presses a second, as the server takes: a third is dropped.
    click(&mut vcx, "user-deafen");
    assert_eq!(controls(&mut vcx), (false, false), "over the budget");
    let later = start + std::time::Duration::from_secs(2);
    vcx.update(|_, cx| shell.update(cx, |s, _| s.set_clock(move || later)));
    click(&mut vcx, "user-deafen");
    assert_eq!(controls(&mut vcx), (true, true));
    click(&mut vcx, "user-deafen");
    assert_eq!(controls(&mut vcx), (false, false));
    let asks: Vec<VoiceAsk> = sent.voice.borrow().clone();
    assert_eq!(
        asks,
        [
            Mute(true),
            Mute(false),
            Deafen(true),
            Mute(true),
            Deafen(false),
            Mute(false)
        ]
        .map(VoiceAsk::Control)
    );
}

/// UI-14: a moderator's mute and deafen of the user in the call reach the
/// user bar: both buttons show off, say why, and do nothing.
#[gpui::test]
fn a_moderators_mute_and_deafen_lock_the_user_bar(cx: &mut TestAppContext) {
    use feat_chat::views::chrome::VoiceButton;
    use owncord_client::types::{DeltaGroup, DeltaKind, Rev, RosterCounts, UserId, VoiceStateRow};
    use owncord_ui::{Key, kit::IconName};

    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    vcx.update(|_, cx| {
        fixtures::call(&models, session(), std::time::Duration::from_secs(5), cx);
        let row = VoiceStateRow {
            channel_id: ch(fixtures::LOUNGE),
            user_id: UserId::new(1).unwrap(),
            muted: false,
            deafened: false,
            server_muted: true,
            server_deafened: true,
            camera: false,
            screenshare: false,
        };
        models.update(cx, |m, cx| {
            m.apply_group(
                DeltaGroup::new(
                    session(),
                    Rev(50),
                    vec![DeltaKind::VoiceRosterChanged {
                        roster: std::sync::Arc::from(vec![row]),
                        counts: RosterCounts::default(),
                    }],
                ),
                cx,
            );
        });
    });
    vcx.run_until_parked();
    let buttons = vcx.update(|_, cx| shell.read(cx).voice_buttons(cx));
    assert_eq!(
        buttons.mic,
        VoiceButton {
            icon: IconName::MicOff,
            label: Key::MutedByModerator,
            disabled: true
        }
    );
    assert_eq!(
        buttons.deafen,
        VoiceButton {
            icon: IconName::HeadphoneOff,
            label: Key::DeafenedByModerator,
            disabled: true
        }
    );
    click(&mut vcx, "user-mute");
    click(&mut vcx, "user-deafen");
    assert!(sent.voice.borrow().is_empty(), "{:?}", sent.voice.borrow());
}

/// G-380: on Windows a press in the top bar comes through the caption hit
/// test, and one that propagates moves the window and loses the click. Every
/// control in the bar takes its press; empty bar still drags.
#[gpui::test]
fn top_bar_controls_take_the_press(cx: &mut TestAppContext) {
    let (_shell, _, mut vcx) = open(cx, size(px(1280.), px(720.)));
    // The member toggle takes the press, and press plus release still click.
    assert!(vcx.debug_bounds("member-list").is_some());
    let at = bounds(&mut vcx, "toggle-members").center();
    assert!(
        !press(&mut vcx, at),
        "toggle-members lets the press through"
    );
    assert!(
        vcx.debug_bounds("member-list").is_none(),
        "click hid the list"
    );
    for name in ["search", "server-tab-0"] {
        let at = bounds(&mut vcx, name).center();
        assert!(!press(&mut vcx, at), "{name} lets the press through");
    }

    // Empty bar between the tabs and the search field.
    let tab = bounds(&mut vcx, "server-tab-0");
    let search = bounds(&mut vcx, "search");
    let gap = gpui::point((tab.right() + search.origin.x) / 2., tab.center().y);
    assert!(press(&mut vcx, gap), "empty bar keeps the drag");

    let (_, _, mut narrow) = open(cx, size(px(640.), px(480.)));
    let at = bounds(&mut narrow, "sidebar-menu").center();
    assert!(
        !press(&mut narrow, at),
        "sidebar-menu lets the press through"
    );
}
