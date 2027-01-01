//! The call in the main pane: when it opens and goes, and the chat beside
//! it. The call view itself is a plain box here (`feat-voice-ui` tests it).

use feat_chat::CallParts;
use gpui::{AnyView, Render, point};
use owncord_client::types::{
    CallStatus, DeltaGroup, DeltaKind, Rev, RosterCounts, ScreenShareState, ServerPolicies,
    SoundShareState, VoiceOwner,
};
use owncord_viewmodel::CallViewChoices;

use super::*;

#[path = "call/buttons.rs"]
mod buttons;
#[path = "call/dm_height.rs"]
mod dm_height;

struct Plain(&'static str);

impl Render for Plain {
    fn render(
        &mut self,
        _: &mut gpui::Window,
        _: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        use gpui::{InteractiveElement as _, Styled as _};
        let name = self.0;
        gpui::div().size_full().debug_selector(move || name.into())
    }
}

/// The share picker draws itself over the window.
struct Picker;

impl Render for Picker {
    fn render(
        &mut self,
        _: &mut gpui::Window,
        _: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        use gpui::{InteractiveElement as _, Styled as _};
        gpui::div()
            .absolute()
            .inset_0()
            .debug_selector(|| "the-picker".into())
    }
}

/// The camera preview while it is open.
struct Preview;

impl Render for Preview {
    fn render(
        &mut self,
        _: &mut gpui::Window,
        _: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        use gpui::{InteractiveElement as _, Styled as _};
        gpui::div()
            .w(px(330.))
            .h(px(260.))
            .debug_selector(|| "the-preview".into())
    }
}

#[derive(Default)]
struct Pressed {
    camera: Cell<u32>,
    screen: Cell<u32>,
    music: Cell<u32>,
    width: Cell<Option<u32>>,
    chat: Cell<Option<bool>>,
    dm_height: Cell<Option<u32>>,
}

fn parts(pressed: &Rc<Pressed>, cx: &mut App) -> CallParts {
    let (camera, width) = (Rc::clone(pressed), Rc::clone(pressed));
    let (screen, music) = (Rc::clone(pressed), Rc::clone(pressed));
    let (height, chat) = (Rc::clone(pressed), Rc::clone(pressed));
    CallParts {
        view: Rc::new(|_, cx| AnyView::from(cx.new(|_| Plain("the-call")))),
        tiles: Rc::new(|_, cx| AnyView::from(cx.new(|_| Plain("the-tiles")))),
        preview: Rc::new(|_, cx| AnyView::from(cx.new(|_| Preview))),
        camera: Rc::new(move |_, _| camera.camera.set(camera.camera.get() + 1)),
        screen: Some(Rc::new(move |_, _| {
            screen.screen.set(screen.screen.get() + 1);
        })),
        share_button: owncord_ui::CardButton::new(cx),
        music: Rc::new(move |_, _| music.music.set(music.music.get() + 1)),
        listening: Rc::new(|_, cx| AnyView::from(cx.new(|_| gpui::Empty))),
        noise: Rc::new(|_, cx| AnyView::from(cx.new(|_| gpui::Empty))),
        picker: Rc::new(|_, cx| AnyView::from(cx.new(|_| Picker))),
        mini: Rc::new(|_, cx| AnyView::from(cx.new(|_| gpui::Empty))),
        volumes: Rc::new(|_, user, _, cx| {
            let name = if user.get() == 2 {
                "volumes-of-2"
            } else {
                "volumes"
            };
            AnyView::from(cx.new(|_| Plain(name)))
        }),
        keep_width: Rc::new(move |w, _| width.width.set(Some(w))),
        keep_chat: Rc::new(move |on, _| chat.chat.set(Some(on))),
        keep_dm_height: Rc::new(move |h, _| height.dm_height.set(Some(h))),
    }
}

struct Open {
    shell: Entity<ServerShell>,
    models: Entity<ViewModels>,
    sent: Rc<Sent>,
    pressed: Rc<Pressed>,
    vcx: VisualTestContext,
}

/// The shell with calls, and this user in one in Lounge.
fn in_call(cx: &mut TestAppContext, window: Size<Pixels>) -> Open {
    let (shell, sent, mut vcx, models) = open_with_models(cx, window);
    let pressed = Rc::<Pressed>::default();
    vcx.update(|w, cx| {
        let parts = parts(&pressed, cx);
        shell.update(cx, |s, cx| s.set_call(parts, w, cx));
        fixtures::call(&models, session(), std::time::Duration::from_secs(5), cx);
    });
    vcx.run_until_parked();
    Open {
        shell,
        models,
        sent,
        pressed,
        vcx,
    }
}

impl Open {
    /// The main pane shows the DM with ann, which is `dm`.
    fn shows_dm(&mut self, dm: i64) {
        self.vcx.update(|_, cx| {
            let dms = vec![fixtures::dm(dm, "ann", 2, "hello")];
            fixtures::set_dms(&self.models, session(), dms, cx);
            let navigator = self.models.read(cx).navigator.clone();
            navigator.update(cx, |n, cx| {
                n.open_channel(session(), ch(dm));
                cx.notify();
            });
        });
    }

    /// What the user shares now.
    fn sharing(&mut self, screen: ScreenShareState, music: SoundShareState) {
        self.vcx.update(|_, cx| {
            let mut status = self.models.read(cx).voice.read(cx).status().clone();
            let CallStatus::Held { media, .. } = &mut status else {
                panic!("no call");
            };
            (media.screen, media.music) = (screen, music);
            self.models.update(cx, |m, cx| {
                m.set_call_status(status, std::time::Instant::now(), cx);
            });
        });
        self.vcx.run_until_parked();
    }

    fn main(&mut self) -> Option<ChannelId> {
        self.vcx.run_until_parked();
        self.vcx
            .update(|_, cx| self.models.read(cx).navigator.read(cx).main_channel())
    }

    fn click_voice(&mut self, channel: i64) {
        self.vcx.update(|_, cx| {
            self.shell
                .update(cx, |s, cx| s.click_voice_channel(ch(channel), cx));
        });
        self.vcx.run_until_parked();
    }

    fn shown(&mut self, name: &'static str) -> bool {
        self.vcx.run_until_parked();
        self.vcx.debug_bounds(name).is_some()
    }

    fn status(&mut self, status: CallStatus) {
        self.vcx.update(|_, cx| {
            self.models.update(cx, |m, cx| {
                m.set_call_status(status, std::time::Instant::now(), cx);
            });
        });
        self.vcx.run_until_parked();
    }

    /// The server switches the text chat of voice channels.
    fn chat_policy(&mut self, on: bool) {
        let mut policies = ServerPolicies::default();
        policies.voice_text_chat = on;
        let group = DeltaGroup::new(
            session(),
            Rev(60),
            vec![DeltaKind::PoliciesChanged {
                policies: policies.into(),
            }],
        );
        self.vcx.update(|_, cx| {
            self.models.update(cx, |m, cx| m.apply_group(group, cx));
        });
        self.vcx.run_until_parked();
    }

    fn choose(&mut self, choices: CallViewChoices) {
        self.vcx.update(|_, cx| {
            self.models
                .update(cx, |m, cx| m.set_call_choices(choices, cx));
        });
        self.vcx.run_until_parked();
    }

    /// The channel whose messages count as read.
    fn read(&mut self) -> Option<ChannelId> {
        self.vcx.update(|_, cx| {
            let n = self.models.read(cx).navigator.read(cx);
            n.visible_panes().main_channel
        })
    }
}

/// A second click on the voice channel opens the call, with its chat in a
/// column on the right that writes to that channel.
#[gpui::test]
fn a_click_on_the_call_s_channel_opens_it_with_its_chat(cx: &mut TestAppContext) {
    let mut o = in_call(cx, size(px(1440.), px(800.)));
    assert_eq!(o.main(), Some(ch(1)), "a join does not take the pane");
    assert!(!o.shown("the-call"));
    o.click_voice(fixtures::LOUNGE);
    assert_eq!(o.main(), Some(ch(fixtures::LOUNGE)));
    let call = bounds(&mut o.vcx, "the-call");
    let chat = bounds(&mut o.vcx, "call-chat-beside");
    assert!(call.right() <= chat.left());
    assert_eq!(chat.size.width, px(360.));
    assert!(o.sent.voice.borrow().is_empty(), "no other join");

    o.vcx.simulate_input("hi all");
    o.vcx.simulate_keystrokes("enter");
    assert_eq!(
        o.sent.sends.borrow().as_slice(),
        [(session(), ch(fixtures::LOUNGE), "hi all".to_owned())]
    );
    click(&mut o.vcx, "voice-camera");
    assert_eq!(o.pressed.camera.get(), 1);
    click(&mut o.vcx, "voice-screen");
    assert_eq!(o.pressed.screen.get(), 1);
    click(&mut o.vcx, "voice-music");
    assert_eq!(o.pressed.music.get(), 1);
}

/// The name in the voice panel leads back to the call, a direct one's to its
/// conversation.
#[gpui::test]
fn the_name_in_the_voice_panel_opens_the_call(cx: &mut TestAppContext) {
    let mut o = in_call(cx, size(px(1440.), px(800.)));
    click(&mut o.vcx, "voice-name");
    assert_eq!(o.main(), Some(ch(fixtures::LOUNGE)));
    assert!(o.shown("the-call"));
    assert!(o.sent.voice.borrow().is_empty(), "no other join");
    o.vcx.update(|_, cx| {
        let dms = vec![fixtures::dm(70, "ann", 2, "hello")];
        fixtures::set_dms(&o.models, session(), dms, cx);
        fixtures::call_in(&o.models, session(), 70, std::time::Duration::ZERO, cx);
    });
    o.vcx.run_until_parked();
    let name = bounds(&mut o.vcx, "voice-name").size;
    assert!(name.width > px(10.), "a name to press: {name:?}");
    click(&mut o.vcx, "voice-name");
    assert_eq!(o.main(), Some(ch(70)));
}

#[gpui::test]
fn the_edge_sizes_the_chat_and_the_width_is_kept(cx: &mut TestAppContext) {
    let mut o = in_call(cx, size(px(1440.), px(800.)));
    o.click_voice(fixtures::LOUNGE);
    let none = gpui::Modifiers::none();
    let left = gpui::MouseButton::Left;
    let from = bounds(&mut o.vcx, "call-chat-edge").center();
    o.vcx.simulate_mouse_down(from, left, none);
    let to = from - point(px(100.), px(0.));
    o.vcx.simulate_mouse_move(to, left, none);
    let chat = bounds(&mut o.vcx, "call-chat-beside");
    assert_eq!(chat.size.width, px(460.));
    assert_eq!(o.pressed.width.get(), None, "kept once, at the end");
    // Past the least room for the call it stops.
    o.vcx.simulate_mouse_move(point(px(0.), from.y), left, none);
    let call = bounds(&mut o.vcx, "the-call").size.width;
    assert!(call >= px(350.), "{call}");
    o.vcx.simulate_mouse_move(to, left, none);
    o.vcx.simulate_mouse_up(to, left, none);
    o.vcx.run_until_parked();
    assert_eq!(o.pressed.width.get(), Some(460));
    o.vcx.simulate_mouse_move(from, None, none);
    let chat = bounds(&mut o.vcx, "call-chat-beside");
    assert_eq!(chat.size.width, px(460.));
}

/// The edge also takes the arrow keys; Home and a double click put the
/// width back.
#[gpui::test]
fn the_edge_takes_keys_and_a_double_click(cx: &mut TestAppContext) {
    let mut o = in_call(cx, size(px(1440.), px(800.)));
    o.click_voice(fixtures::LOUNGE);
    let none = gpui::Modifiers::none();
    let at = bounds(&mut o.vcx, "call-chat-edge").center();
    o.vcx.simulate_click(at, none);
    assert_eq!(o.pressed.width.get(), None, "a press alone moves nothing");
    let found = (0..40).any(|_| {
        o.vcx.simulate_keystrokes("tab left");
        o.pressed.width.get().is_some()
    });
    assert!(found, "Tab reaches the edge");
    o.vcx.simulate_keystrokes("home");
    let mut keys = |keys: &str| {
        o.vcx.simulate_keystrokes(keys);
        let drawn = bounds(&mut o.vcx, "call-chat-beside").size.width;
        (drawn, o.pressed.width.get())
    };
    assert_eq!(keys("left left"), (px(392.), Some(392)));
    assert_eq!(keys("shift-left"), (px(456.), Some(456)));
    assert_eq!(keys("right"), (px(440.), Some(440)));
    assert_eq!(keys("home"), (px(360.), Some(360)));
    assert_eq!(keys("left"), (px(376.), Some(376)));
    let at = bounds(&mut o.vcx, "call-chat-edge").center();
    for click_count in [1, 2] {
        o.vcx.simulate_event(gpui::MouseDownEvent {
            button: gpui::MouseButton::Left,
            position: at,
            modifiers: none,
            click_count,
            first_mouse: false,
        });
        o.vcx.simulate_mouse_up(at, gpui::MouseButton::Left, none);
    }
    assert_eq!(o.pressed.width.get(), Some(360));
}

/// The call takes the width of the member list; its button opens the list for
/// the moment, without the room's facts, and after the call it is back.
#[gpui::test]
fn the_members_make_room_for_the_call(cx: &mut TestAppContext) {
    let mut o = in_call(cx, size(px(1400.), px(800.)));
    assert!(o.shown("member-list") && o.shown("room-info"));
    o.vcx.update(|_, cx| {
        o.models.update(cx, |m, cx| {
            m.open_call(cx);
            // The app does it with every step of the navigator.
            m.refresh_chat_shown(cx);
        });
    });
    assert!(o.shown("the-call") && !o.shown("member-list"));
    click(&mut o.vcx, "toggle-members");
    assert!(o.shown("member-list") && !o.shown("room-info"));
    click(&mut o.vcx, "toggle-members");
    assert!(!o.shown("member-list"));
    o.status(CallStatus::Idle);
    assert!(o.shown("member-list"));
}

#[gpui::test]
fn a_narrow_window_has_the_chat_below(cx: &mut TestAppContext) {
    let mut o = in_call(cx, size(px(700.), px(800.)));
    o.vcx.update(|_, cx| {
        o.models.update(cx, |m, cx| m.open_call(cx));
    });
    assert!(o.shown("the-call"));
    assert!(!o.shown("call-chat-beside") && o.shown("call-chat-below"));
}

/// In a narrow window the voice panel is folded away: the camera preview
/// shows over the chat, above the bottom bar.
#[gpui::test]
fn the_camera_preview_shows_in_a_narrow_window(cx: &mut TestAppContext) {
    let mut o = in_call(cx, size(px(700.), px(800.)));
    assert!(!o.shown("sidebar"));
    let (preview, bar) = (
        bounds(&mut o.vcx, "the-preview"),
        bounds(&mut o.vcx, "user-bar"),
    );
    assert!(preview.left() >= px(0.) && preview.right() <= px(700.));
    assert!(preview.top() >= px(0.) && preview.bottom() <= bar.top());
    // With the panel open over the chat it stands above that, once.
    click(&mut o.vcx, "sidebar-menu");
    assert!(o.shown("sidebar"));
    let (preview, panel) = (
        bounds(&mut o.vcx, "the-preview"),
        bounds(&mut o.vcx, "voice-panel"),
    );
    assert!(preview.bottom() <= panel.top(), "{preview:?} {panel:?}");
}

/// The chat goes with the server's switch, also during the call; one that
/// does not show is not being read.
#[gpui::test]
fn the_chat_follows_the_servers_switch_and_the_users_choice(cx: &mut TestAppContext) {
    let mut o = in_call(cx, size(px(1440.), px(800.)));
    let lounge = Some(ch(fixtures::LOUNGE));
    o.click_voice(fixtures::LOUNGE);
    assert_eq!(o.read(), lounge);
    o.chat_policy(false);
    assert!(o.shown("the-call") && !o.shown("call-chat-beside"));
    assert_eq!(o.read(), None);
    o.chat_policy(true);
    assert!(o.shown("call-chat-beside"));
    assert_eq!(o.read(), lounge);
    o.choose(CallViewChoices {
        chat: false,
        ..CallViewChoices::default()
    });
    assert!(!o.shown("call-chat-beside"));
    assert_eq!(o.read(), None);

    // The call ends: the channel's chat stays, and is read again.
    o.status(CallStatus::Idle);
    assert_eq!(o.main(), lounge);
    assert!(!o.shown("the-call"));
    assert_eq!(o.read(), lounge);
}

/// Without a chat there is nothing left of a call that ended; one that
/// moves takes the pane along.
#[gpui::test]
fn the_pane_goes_where_the_call_goes(cx: &mut TestAppContext) {
    let mut o = in_call(cx, size(px(1440.), px(800.)));
    o.chat_policy(false);
    o.click_voice(fixtures::LOUNGE);
    let owner = VoiceOwner {
        session_id: session(),
        channel: ch(11),
        join_attempt: owncord_client::types::JoinAttempt(2),
        request_id: owncord_client::types::RequestId::from_random_bytes([2; 16]),
    };
    o.status(CallStatus::Joining {
        session: session(),
        channel: ch(11),
        moved: false,
        resumes: Default::default(),
    });
    o.status(CallStatus::Held {
        owner,
        moved: false,
        media: owncord_client::types::CallMedia::default(),
    });
    assert_eq!(o.main(), Some(ch(11)));
    assert!(o.shown("the-call"));
    o.status(CallStatus::Idle);
    assert_eq!(o.main(), Some(ch(1)), "where the user was before");
    assert!(!o.shown("the-call"));
}

/// A click on somebody in the user's call puts their video on the stage.
#[gpui::test]
fn a_click_on_a_person_shows_their_video(cx: &mut TestAppContext) {
    use owncord_client::types::{UserId, VideoKind, VideoSource};
    let mut o = in_call(cx, size(px(1440.), px(800.)));
    o.vcx.update(|_, cx| {
        fixtures::lounge(&o.models, session(), 3, &[2], &[2, 3], cx);
    });
    o.vcx.run_until_parked();
    let user = |n| UserId::new(n).unwrap();
    let press = |o: &mut Open, channel: i64, n: i64| {
        o.vcx.update(|_, cx| {
            o.shell
                .update(cx, |s, cx| s.click_participant(ch(channel), user(n), cx));
        });
        o.vcx.run_until_parked();
        o.vcx.update(|_, cx| {
            let grid = o.models.read(cx).call_grid.read(cx);
            (grid.stage(), grid.watched())
        })
    };
    let screen = VideoSource {
        user: user(2),
        kind: VideoKind::Screen,
    };
    assert_eq!(
        press(&mut o, fixtures::LOUNGE, 2),
        (Some(screen), vec![user(2)])
    );
    assert!(o.shown("the-call"));
}

/// Out of the call of somebody with a video, a click on them joins it and then
/// shows them, also when the channel asks for its password first.
#[gpui::test]
fn a_click_on_a_person_elsewhere_joins_and_shows_their_video(cx: &mut TestAppContext) {
    use owncord_client::types::{UserId, VideoKind, VideoSource, WsErrorCode};
    let mut o = in_call(cx, size(px(1440.), px(800.)));
    let user = |n| UserId::new(n).unwrap();
    let lounge = ch(fixtures::LOUNGE);
    let end = |o: &mut Open| {
        o.vcx.update(|_, cx| {
            let now = std::time::Instant::now();
            o.models
                .update(cx, |m, cx| m.set_call_status(CallStatus::Idle, now, cx));
        });
    };
    let join = |o: &mut Open| {
        o.vcx.update(|_, cx| {
            fixtures::call(&o.models, session(), Duration::from_secs(1), cx);
            (o.models.read(cx).call_grid.read(cx)).stage()
        })
    };
    let press = |o: &mut Open, n: i64| {
        o.vcx.update(|_, cx| {
            o.shell
                .update(cx, |s, cx| s.click_participant(lounge, user(n), cx));
        });
        o.vcx.run_until_parked();
    };
    end(&mut o);
    o.vcx.update(|_, cx| {
        fixtures::lounge(&o.models, session(), 3, &[2], &[2, 3], cx);
    });
    o.vcx.run_until_parked();
    let screen = |n| VideoSource {
        user: user(n),
        kind: VideoKind::Screen,
    };
    // The one clicked last.
    press(&mut o, 3);
    press(&mut o, 2);
    let joins = [
        VoiceAsk::Join(session(), lounge),
        VoiceAsk::Join(session(), lounge),
    ];
    assert_eq!(*o.sent.voice.borrow(), joins);
    assert_eq!(join(&mut o), Some(screen(2)));
    assert!(o.shown("the-call"));

    // The password first.
    end(&mut o);
    press(&mut o, 3);
    let refuse = |o: &mut Open, code| {
        o.vcx.update(|_, cx| {
            let voice = o.models.read(cx).voice.clone();
            voice.update(cx, |v, cx| {
                cx.notify();
                v.join_refused(session(), lounge, Some(code))
            })
        })
    };
    assert!(refuse(&mut o, WsErrorCode::PasswordRequired));
    assert_eq!(join(&mut o), Some(screen(3)));

    // Not after a refusal, nor after a click on the channel alone.
    end(&mut o);
    press(&mut o, 2);
    assert!(!refuse(&mut o, WsErrorCode::ChannelFull));
    assert_eq!(join(&mut o), None);
    end(&mut o);
    press(&mut o, 2);
    o.vcx.update(|_, cx| {
        o.shell
            .update(cx, |s, cx| s.click_voice_channel(lounge, cx));
    });
    assert_eq!(join(&mut o), None);
}

/// A DM's call has its panel above the messages, and while somebody shows
/// video the tiles are in it.
#[gpui::test]
fn a_dm_call_has_its_videos_in_the_panel(cx: &mut TestAppContext) {
    use owncord_client::types::{SharedSound, SoundSource, UserId, VoiceStateRow};
    const DM: i64 = 60;
    let mut o = in_call(cx, size(px(1440.), px(800.)));
    let people = |o: &mut Open, camera: bool| {
        let roster = [(1, false), (2, camera)].map(|(n, camera)| VoiceStateRow {
            channel_id: ch(DM),
            user_id: UserId::new(n).unwrap(),
            muted: false,
            deafened: false,
            server_muted: false,
            server_deafened: false,
            camera,
            screenshare: false,
        });
        let group = DeltaGroup::new(
            session(),
            Rev(61),
            vec![DeltaKind::VoiceRosterChanged {
                roster: roster.into(),
                counts: RosterCounts::default(),
            }],
        );
        o.vcx.update(|_, cx| {
            o.models.update(cx, |m, cx| m.apply_group(group, cx));
        });
        o.vcx.run_until_parked();
    };
    o.shows_dm(DM);
    people(&mut o, false);
    o.vcx.update(|_, cx| {
        fixtures::call_in(&o.models, session(), DM, std::time::Duration::ZERO, cx);
    });
    assert!(o.shown("call-camera") && !o.shown("the-call"));
    let picker = bounds(&mut o.vcx, "the-picker");
    assert_eq!(picker.size, size(px(1440.), px(800.)), "over everything");
    for name in ["call-camera", "call-screen"] {
        let at = o.vcx.debug_bounds(name).unwrap().center();
        o.vcx.simulate_click(at, gpui::Modifiers::none());
    }
    assert_eq!((o.pressed.camera.get(), o.pressed.screen.get()), (1, 1));

    // The switch for voice channels says nothing about conversations.
    o.chat_policy(false);
    people(&mut o, true);
    assert!(o.shown("the-tiles") && o.shown("composer"));
    assert!(o.shown("call-camera") && !o.shown("the-call"));
    assert_eq!(o.read(), Some(ch(DM)));

    people(&mut o, false);
    assert!(!o.shown("the-tiles") && o.shown("call-camera"));
    // Music has a tile too.
    for (sounds, opens) in [(vec![2], true), (vec![], false)] {
        let sounds = sounds.into_iter().map(|n| SoundSource {
            user: UserId::new(n).unwrap(),
            sound: SharedSound::Music,
        });
        let status = o.vcx.update(|_, cx| {
            let status = o.models.read(cx).voice.read(cx).status().clone();
            let CallStatus::Held {
                owner,
                mut media,
                moved,
            } = status
            else {
                panic!("no call");
            };
            media.shared_sounds = sounds.collect();
            CallStatus::Held {
                owner,
                media,
                moved,
            }
        });
        o.status(status);
        assert_eq!(o.shown("the-tiles"), opens);
    }
    // The pane stays with the conversation after the call.
    people(&mut o, true);
    o.status(CallStatus::Idle);
    assert_eq!(o.main(), Some(ch(DM)));
    assert!(!o.shown("the-tiles") && o.shown("composer"));
}

/// The picker as `feat-voice-ui` draws it: in a modal of its own, with the
/// focus. It counts the Escapes that reach it.
struct Modal {
    focus: gpui::FocusHandle,
    escapes: Rc<Cell<u32>>,
}

impl Render for Modal {
    fn render(
        &mut self,
        _: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        use gpui::InteractiveElement as _;
        let escapes = Rc::clone(&self.escapes);
        let body = gpui::div().track_focus(&self.focus).on_key_down({
            move |ev: &gpui::KeyDownEvent, _, _| {
                if ev.keystroke.key == "escape" {
                    escapes.set(escapes.get() + 1);
                }
            }
        });
        let t = owncord_ui::Theme::of(cx);
        owncord_ui::dialog::modal(t, "the-modal", &self.focus, body)
    }
}

/// The shell's shortcuts rest while a picker is open over it.
#[gpui::test]
fn a_picker_keeps_the_keys(cx: &mut TestAppContext) {
    let mut o = in_call(cx, size(px(1280.), px(720.)));
    let escapes = Rc::new(Cell::new(0));
    let count = Rc::clone(&escapes);
    o.vcx.update(|w, cx| {
        let mut parts = parts(&o.pressed, cx);
        parts.picker = Rc::new(move |w, cx| {
            let focus = cx.focus_handle();
            w.focus(&focus, cx);
            let escapes = Rc::clone(&count);
            AnyView::from(cx.new(|_| Modal { focus, escapes }))
        });
        o.shell.update(cx, |s, cx| s.set_call(parts, w, cx));
    });
    o.vcx.run_until_parked();
    let before = o.main();
    o.vcx.simulate_keystrokes("ctrl-k alt-down ctrl-f escape");
    assert_eq!(o.main(), before);
    assert_eq!(escapes.get(), 1, "it still has the focus");
}

/// The volume menu of a person shows how loud what they share plays.
#[gpui::test]
fn the_volume_menu_has_the_volumes_of_what_a_person_shares(cx: &mut TestAppContext) {
    let mut o = in_call(cx, size(px(1280.), px(720.)));
    let row = bounds(&mut o.vcx, "participant-2").center();
    o.vcx
        .simulate_mouse_down(row, gpui::MouseButton::Right, gpui::Modifiers::default());
    o.vcx
        .simulate_mouse_up(row, gpui::MouseButton::Right, gpui::Modifiers::default());
    assert!(o.shown("volume-menu") && o.shown("volumes-of-2"));
}

/// The lock after the name of a voice channel that asks for a password.
#[gpui::test]
fn a_voice_channel_with_a_password_has_a_lock(cx: &mut TestAppContext) {
    let mut o = in_call(cx, size(px(1440.), px(800.)));
    o.click_voice(fixtures::LOUNGE);
    assert!(!o.shown("main-locked"));
    let channels = (fixtures::channels().iter())
        .map(|c| {
            let mut c = (**c).clone();
            c.voice.locked = c.id == ch(fixtures::LOUNGE);
            std::sync::Arc::new(c)
        })
        .collect();
    let kinds = vec![DeltaKind::ChannelTreeChanged { channels }];
    let group = DeltaGroup::new(session(), Rev(61), kinds);
    let models = o.models.clone();
    o.vcx
        .update(|_, cx| models.update(cx, |m, cx| m.apply_group(group, cx)));
    assert!(o.shown("main-locked"));
}

/// UI-184: a narrow window has the buttons of what is shared in its strip,
/// and only while that runs.
#[gpui::test]
fn the_strip_has_what_is_shared(cx: &mut TestAppContext) {
    let mut o = in_call(cx, size(px(642.), px(480.)));
    assert!(o.shown("voice-strip"));
    assert!(!o.shown("voice-strip-screen") && !o.shown("voice-strip-music"));

    o.sharing(ScreenShareState::On, SoundShareState::On);
    let strip = bounds(&mut o.vcx, "voice-strip");
    let leave = bounds(&mut o.vcx, "voice-strip-leave");
    assert!(leave.right() <= strip.right() && strip.right() <= px(642.));
    click(&mut o.vcx, "voice-strip-screen");
    assert_eq!((o.pressed.screen.get(), o.pressed.music.get()), (1, 0));
    click(&mut o.vcx, "voice-strip-music");
    assert_eq!((o.pressed.screen.get(), o.pressed.music.get()), (1, 1));

    o.sharing(ScreenShareState::Off, SoundShareState::On);
    assert!(!o.shown("voice-strip-screen") && o.shown("voice-strip-music"));
}

/// The narrowest iPhone has room for the buttons of a call, side by side.
#[gpui::test]
fn a_phone_has_the_buttons_of_the_call(cx: &mut TestAppContext) {
    let mut o = in_call(cx, size(px(375.), px(667.)));
    let buttons = [
        "user-mute",
        "user-deafen",
        "user-settings",
        "voice-strip-leave",
        "direct-dock",
    ]
    .map(|id| bounds(&mut o.vcx, id));
    for two in buttons.windows(2) {
        assert!(two[0].right() <= two[1].left(), "{two:?}");
    }
    assert!(buttons.iter().all(|b| b.size.width >= px(28.)));
    assert!(buttons[4].right() <= px(375.));
}
