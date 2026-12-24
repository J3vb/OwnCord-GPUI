//! The call's buttons that are off, and the microphone of somebody who can
//! only listen.

use std::time::Instant;

use owncord_client::types::{CallMedia, SessionId, ShareRights};
use owncord_ui::{Key, kit::IconName};

use super::*;

const DM: i64 = 60;

fn status(o: &mut Open, change: impl FnOnce(&mut CallStatus)) {
    o.vcx.update(|_, cx| {
        let mut status = o.models.read(cx).voice.read(cx).status().clone();
        change(&mut status);
        o.models
            .update(cx, |m, cx| m.set_call_status(status, Instant::now(), cx));
    });
    o.vcx.run_until_parked();
}

/// The engine reports `change` for the held call.
fn media(o: &mut Open, change: impl FnOnce(&mut CallMedia)) {
    status(o, |s| {
        let CallStatus::Held { media, .. } = s else {
            panic!("no call");
        };
        change(media);
    });
}

fn joining(session: SessionId, channel: i64) -> CallStatus {
    CallStatus::Joining {
        session,
        channel: ch(channel),
        moved: false,
        resumes: Default::default(),
    }
}

/// Presses the three buttons and says which of them did something.
fn pressed(o: &mut Open, names: [&'static str; 3]) -> [u32; 3] {
    let count = |o: &Open| {
        [&o.pressed.camera, &o.pressed.screen, &o.pressed.music].map(|pressed| pressed.get())
    };
    let before = count(o);
    for name in names {
        click(&mut o.vcx, name);
    }
    let after = count(o);
    [0, 1, 2].map(|n| after[n] - before[n])
}

#[gpui::test]
fn who_can_only_listen_sees_a_locked_microphone(cx: &mut TestAppContext) {
    let mut o = in_call(cx, size(px(1280.), px(720.)));
    let mic = |o: &mut Open| o.vcx.update(|_, cx| o.shell.read(cx).voice_buttons(cx).mic);
    assert_eq!(mic(&mut o).label, Key::Mute);
    type Set = fn(&mut CallMedia, bool);
    let cases: [(Set, Key); 2] = [
        (|m, on| m.listen_only = on, Key::MicNotAllowed),
        (|m, on| m.no_microphone = on, Key::MicListenOnly),
    ];
    for (set, label) in cases {
        media(&mut o, |m| set(m, true));
        let button = mic(&mut o);
        assert_eq!(
            (button.icon, button.label, button.disabled),
            (IconName::MicOff, label, true)
        );
        click(&mut o.vcx, "user-mute");
        assert!(o.sent.voice.borrow().is_empty());
        media(&mut o, |m| set(m, false));
        assert_eq!(mic(&mut o).label, Key::Mute);
    }
}

#[gpui::test]
fn the_voice_panels_buttons_need_the_call_and_the_right(cx: &mut TestAppContext) {
    const NAMES: [&str; 3] = ["voice-camera", "voice-screen", "voice-music"];
    let mut o = in_call(cx, size(px(1440.), px(800.)));
    let sound = |sound| ShareRights {
        camera: false,
        screen: false,
        sound,
    };
    media(&mut o, |m| m.rights = sound(false));
    assert_eq!(pressed(&mut o, NAMES), [0, 0, 0]);
    media(&mut o, |m| m.rights = sound(true));
    assert_eq!(pressed(&mut o, NAMES), [0, 0, 1]);
    media(&mut o, |m| m.rights = ShareRights::default());
    assert_eq!(pressed(&mut o, NAMES), [1, 1, 1]);
    status(&mut o, |s| *s = joining(session(), fixtures::LOUNGE));
    assert_eq!(pressed(&mut o, NAMES), [0, 0, 0]);
}

#[gpui::test]
fn the_dm_panels_buttons_need_the_call_and_the_right(cx: &mut TestAppContext) {
    const NAMES: [&str; 3] = ["call-camera", "call-screen", "call-music"];
    let mut o = in_call(cx, size(px(1440.), px(800.)));
    o.vcx.update(|_, cx| {
        let dms = vec![fixtures::dm(DM, "ann", 2, "hello")];
        fixtures::set_dms(&o.models, session(), dms, cx);
        let navigator = o.models.read(cx).navigator.clone();
        navigator.update(cx, |n, cx| {
            n.open_channel(session(), ch(DM));
            cx.notify();
        });
    });
    status(&mut o, |s| *s = joining(session(), DM));
    assert_eq!(pressed(&mut o, NAMES), [0, 0, 0]);
    o.vcx.update(|_, cx| {
        fixtures::call_in(&o.models, session(), DM, std::time::Duration::ZERO, cx);
    });
    assert_eq!(pressed(&mut o, NAMES), [1, 1, 1]);
    media(&mut o, |m| {
        m.rights = ShareRights {
            screen: false,
            ..ShareRights::default()
        };
    });
    assert_eq!(pressed(&mut o, NAMES), [1, 0, 1]);
}
