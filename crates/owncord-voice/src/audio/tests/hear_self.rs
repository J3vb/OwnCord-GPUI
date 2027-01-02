//! The microphone test: the user hears themselves outside a call.

use super::*;

/// The samples of ten periods of the open output; empty when none is open.
fn play(rig: &SharedRig) -> Vec<f32> {
    let mut rig = rig.lock().unwrap();
    let Some(output) = rig.output.as_mut() else {
        return Vec::new();
    };
    let mut out = vec![0.0; FRAME * 10];
    (output.data)(&mut out, 1);
    out
}

fn both_open(rig: &SharedRig) -> bool {
    open_input(rig).is_some() && open_output(rig).is_some()
}

/// Speaks until the output plays it, at the level it should have.
fn heard(rig: &SharedRig, value: f32) {
    until_blocking("the own voice", || {
        for _ in 0..4 {
            speak(rig, FRAME, value);
        }
        play(rig).iter().any(|s| (*s - value).abs() < 1e-3)
    });
}

#[test]
fn the_user_hears_themselves_until_the_test_ends() {
    let rig = rig();
    let a = audio(&rig);
    a.preview_microphone(MicPreview::Hear);
    until_blocking("both devices", || both_open(&rig));
    heard(&rig, 0.25);
    assert!(!a.preview_failed());
    // Back to the level alone: the speakers close, the microphone stays.
    a.preview_microphone(MicPreview::Level);
    until_blocking("no speakers", || open_output(&rig).is_none());
    assert!(open_input(&rig).is_some());
    a.mixer().with(|m| {
        m.mix(&mut [0.0; FRAME], 1);
        assert_eq!(m.lanes(), 0, "its track is gone");
    });
    a.preview_microphone(MicPreview::Off);
    until_blocking("no microphone", || open_input(&rig).is_none());
}

/// Edge case: a call starts during the test. Its track is gone before the
/// call has a microphone, and it does not come back after the call.
#[test]
fn a_call_ends_the_test() {
    let rig = rig();
    let a = audio(&rig);
    a.preview_microphone(MicPreview::Hear);
    until_blocking("both devices", || both_open(&rig));
    heard(&rig, 0.25);
    a.start_call(1);
    a.mixer().with(|m| {
        m.mix(&mut [0.0; FRAME], 1);
        assert_eq!(m.lanes(), 0, "its track is gone");
    });
    a.end_call();
    until_blocking("no speakers", || open_output(&rig).is_none());
    // The microphone closes with the call and opens again after the speakers.
    until_blocking("the level goes on", || open_input(&rig).is_some());
}

/// Edge case: the engine starts over without a call. The test that ran says
/// that nobody hears it.
#[test]
fn a_test_that_the_engine_ends_says_so() {
    let rig = rig();
    let a = audio(&rig);
    a.preview_microphone(MicPreview::Hear);
    until_blocking("both devices", || both_open(&rig));
    a.end_call();
    assert!(a.preview_failed());
    until_blocking("no speakers", || open_output(&rig).is_none());
}

/// Edge case: the settings are slower than the call and ask for the test once
/// more. What is said goes to the call only.
#[test]
fn a_test_asked_for_in_a_call_does_not_play() {
    let rig = rig();
    let a = audio(&rig);
    a.preview_microphone(MicPreview::Hear);
    until_blocking("both devices", || both_open(&rig));
    heard(&rig, 0.25);
    let frames = Arc::new(Frames::default());
    a.start_call(1);
    a.attach_microphone(Some(frames.clone()));
    // The settings are slower to notice, and ask once more.
    a.preview_microphone(MicPreview::Hear);
    until_blocking("a frame of the call", || {
        speak(&rig, FRAME, 0.25);
        frames.count() > 0
    });
    play(&rig);
    assert!(play(&rig).iter().all(|s| *s == 0.0));
    a.end_call();
    until_blocking("no speakers", || open_output(&rig).is_none());
    let before = frames.count();
    until_blocking("the level goes on", || speak(&rig, FRAME, 0.25));
    assert_eq!(frames.count(), before);
}

#[test]
fn a_test_nobody_can_hear_says_so() {
    let rig = rig();
    rig.lock().unwrap().outputs.clear();
    let a = audio(&rig);
    a.preview_microphone(MicPreview::Hear);
    until_blocking("the failure", || a.preview_failed());
    // The next one starts afresh.
    a.preview_microphone(MicPreview::Off);
    let speakers = device("spk-1", DeviceKind::AudioOutput, true);
    rig.lock().unwrap().outputs.push(speakers);
    a.listed_devices();
    a.preview_microphone(MicPreview::Hear);
    until_blocking("both devices", || both_open(&rig));
    assert!(!a.preview_failed());
}

/// The device comes while the test waits for it: it can be heard after all.
#[test]
fn a_test_that_can_be_heard_again_takes_its_failure_back() {
    let rig = rig();
    let speakers = std::mem::take(&mut rig.lock().unwrap().outputs);
    let a = audio(&rig);
    a.preview_microphone(MicPreview::Hear);
    until_blocking("the failure", || a.preview_failed());
    rig.lock().unwrap().outputs = speakers;
    a.listed_devices();
    until_blocking("both devices", || both_open(&rig));
    until_blocking("no failure", || !a.preview_failed());
}
