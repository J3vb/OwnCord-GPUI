//! A microphone that is unplugged, or opens and sends nothing.

use super::*;

/// The chosen microphone is unplugged and its stream says nothing, as a sound
/// server moves it to another one: told, also when it went while muted. A
/// device the user goes on with by choice is not.
#[test]
fn an_unplugged_microphone_is_told_when_its_stream_reports_nothing() {
    let choose = |a: &SystemAudio, input: &str| {
        a.select(&DeviceSelection {
            input: Some(id(input)),
            ..DeviceSelection::default()
        });
    };
    for muted in [false, true] {
        let rig = rig();
        let a = audio(&rig);
        let mut events = a.take_events().unwrap();
        choose(&a, "mic-2");
        a.start_call(1);
        a.attach_microphone(Some(Arc::new(Frames::default())));
        let on = |mic: &str| until_blocking(mic, || open_input(&rig).as_deref() == Some(mic));
        on("mic-2");
        until_blocking("counted", || a.mic_opens() == 1);
        a.set_muted(muted);
        if muted {
            until_blocking("closed", || open_input(&rig).is_none());
        }
        let unplug = |mic: &str| rig.lock().unwrap().inputs.retain(|d| d.id != id(mic));
        unplug("mic-2");
        a.listed_devices();
        a.set_muted(false);
        on("mic-1");
        until_blocking("counted again", || a.mic_opens() == 2);
        let mut told = None;
        until_blocking("the report", || {
            told = events.try_recv().ok();
            told.is_some()
        });
        let report = DeviceReport {
            kind: DeviceKind::AudioInput,
            status: DeviceStatus::Switched,
        };
        assert_eq!(told, Some(AudioEvent::Device { call: 1, report }));
        let mic = |name| device(name, DeviceKind::AudioInput, false);
        rig.lock()
            .unwrap()
            .inputs
            .extend([mic("mic-3"), mic("mic-4")]);
        choose(&a, "mic-3");
        on("mic-3");
        unplug("mic-3");
        choose(&a, "mic-4");
        on("mic-4");
        nap(CHECK_EVERY);
        assert!(events.try_recv().is_err(), "chosen, not lost: {muted}");
    }
}

/// The chosen microphone is not plugged in at the join: told once, however
/// often the user mutes.
#[test]
fn a_chosen_microphone_that_is_not_there_at_the_join_is_told_once() {
    let rig = rig();
    rig.lock().unwrap().inputs.truncate(1);
    let a = audio(&rig);
    let mut events = a.take_events().unwrap();
    a.select(&DeviceSelection {
        input: Some(id("mic-2")),
        ..DeviceSelection::default()
    });
    a.start_call(1);
    a.attach_microphone(Some(Arc::new(Frames::default())));
    for _ in 0..2 {
        until_blocking("open", || open_input(&rig).as_deref() == Some("mic-1"));
        a.set_muted(true);
        until_blocking("closed", || open_input(&rig).is_none());
        a.set_muted(false);
    }
    until_blocking("open", || open_input(&rig).is_some());
    nap(CHECK_EVERY);
    let report = DeviceReport {
        kind: DeviceKind::AudioInput,
        status: DeviceStatus::Switched,
    };
    let told: Vec<_> = std::iter::from_fn(|| events.try_recv().ok()).collect();
    assert_eq!(told, [AudioEvent::Device { call: 1, report }]);
}

/// The system keeps the microphones away from the app: told as that, and as
/// working again once the user allowed it.
#[test]
fn a_microphone_the_system_keeps_from_the_app_is_told_as_refused() {
    let rig = rig();
    rig.lock().unwrap().kept_away = true;
    let a = audio(&rig);
    let mut events = a.take_events().unwrap();
    a.start_call(1);
    a.attach_microphone(Some(Arc::new(Frames::default())));
    let mut next = |what: &str| {
        let mut told = None;
        until_blocking(what, || {
            told = events.try_recv().ok();
            told.is_some()
        });
        told.unwrap()
    };
    let of = |status| AudioEvent::Device {
        call: 1,
        report: DeviceReport {
            kind: DeviceKind::AudioInput,
            status,
        },
    };
    assert_eq!(next("the refusal"), of(DeviceStatus::Refused));
    rig.lock().unwrap().kept_away = false;
    a.select(&DeviceSelection {
        input: Some(id("mic-2")),
        ..DeviceSelection::default()
    });
    until_blocking("open", || open_input(&rig).as_deref() == Some("mic-2"));
}

/// The user asks for the microphone once more: it opens at once, and the
/// failure that was told is taken back. In a call where one works, the ask
/// changes nothing.
#[test]
fn a_microphone_that_was_kept_away_opens_when_asked_for_again() {
    let rig = rig();
    rig.lock().unwrap().kept_away = true;
    let a = audio(&rig);
    let mut events = a.take_events().unwrap();
    a.start_call(1);
    a.attach_microphone(Some(Arc::new(Frames::default())));
    let mut told = Vec::new();
    until_blocking("the refusal", || {
        told.extend(events.try_recv());
        !told.is_empty()
    });
    // By itself it opens a whole REFUSE_EXPIRY after a refusal: only an ask
    // makes three of them fit in one.
    let refused = Instant::now();
    let tries = || rig.lock().unwrap().tried.len();
    for _ in 0..2 {
        let before = tries();
        a.retry_microphone();
        until_blocking("another try", || tries() > before);
    }
    rig.lock().unwrap().kept_away = false;
    a.retry_microphone();
    until_blocking("open", || open_input(&rig).as_deref() == Some("mic-1"));
    assert!(refused.elapsed() < REFUSE_EXPIRY * 2, "not by itself");
    until_blocking("working", || {
        speak(&rig, FRAME, 0.25);
        // The user's own ring is told here too.
        let device = |e: &AudioEvent| matches!(e, AudioEvent::Device { .. });
        told.extend(events.try_recv().ok().filter(device));
        told.len() == 2
    });
    let of = |status| AudioEvent::Device {
        call: 1,
        report: DeviceReport {
            kind: DeviceKind::AudioInput,
            status,
        },
    };
    let want = [DeviceStatus::Refused, DeviceStatus::Working].map(of);
    assert_eq!(told, want);
    let tried = rig.lock().unwrap().tried.len();
    a.retry_microphone();
    nap(CHECK_EVERY * 2);
    assert_eq!(rig.lock().unwrap().tried.len(), tried, "one works");
}

/// The only microphone takes the stream and sends nothing, until its start is
/// given up: the call is heard meanwhile, the failure is told, and another
/// microphone that is chosen then opens.
#[test]
fn a_microphone_that_does_not_start_holds_up_neither_playout_nor_the_next_choice() {
    let rig = rig();
    let (give_up, hangs) = std::sync::mpsc::sync_channel(1);
    {
        let mut r = rig.lock().unwrap();
        r.inputs.truncate(1);
        r.input_hangs = Some(hangs);
    }
    let a = audio(&rig);
    let mut events = a.take_events().unwrap();
    a.attach_microphone(Some(Arc::new(Frames::default())));
    a.start_call(1);
    until_blocking("the microphone tried", || {
        rig.lock().unwrap().input_hangs.is_none()
    });
    let heard = open_output(&rig);
    give_up.send(()).unwrap();
    assert_eq!(heard.as_deref(), Some("spk-1"), "meanwhile");
    let mut told = None;
    until_blocking("the report", || {
        told = events.try_recv().ok();
        told.is_some()
    });
    let report = DeviceReport {
        kind: DeviceKind::AudioInput,
        status: DeviceStatus::Failed,
    };
    assert_eq!(told, Some(AudioEvent::Device { call: 1, report }));
    let other = device("mic-2", DeviceKind::AudioInput, false);
    rig.lock().unwrap().inputs.push(other);
    a.select(&DeviceSelection {
        input: Some(id("mic-2")),
        ..DeviceSelection::default()
    });
    until_blocking("the other one", || {
        open_input(&rig).as_deref() == Some("mic-2")
    });
}

/// The microphone's stream broke, the user muted, and the OS default moved
/// meanwhile: the unmute opens the new default without a word, since the
/// old device is still there.
#[test]
fn a_default_that_moved_while_muted_is_not_a_switch() {
    let rig = rig();
    let (a, _frames) = start(&rig);
    let mut events = a.take_events().unwrap();
    rig.lock()
        .unwrap()
        .input
        .as_ref()
        .unwrap()
        .health
        .report(Fault::Fatal);
    until_blocking("the stream closed", || open_input(&rig).is_none());
    a.set_muted(true);
    {
        let mut r = rig.lock().unwrap();
        for d in &mut r.inputs {
            d.is_default = d.id == id("mic-2");
        }
    }
    let _ = a.devices();
    nap(CHECK_EVERY * 2);
    a.set_muted(false);
    until_blocking("the new default", || {
        open_input(&rig).as_deref() == Some("mic-2")
    });
    while let Ok(e) = events.try_recv() {
        assert!(!matches!(e, AudioEvent::Device { .. }), "{e:?}");
    }
}
