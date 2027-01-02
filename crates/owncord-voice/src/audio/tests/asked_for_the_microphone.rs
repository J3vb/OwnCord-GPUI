//! The first call on a phone, while the user is asked for the microphone.

use super::*;

/// The others are heard before the answer, and nothing is reported as broken;
/// the microphone follows the answer by itself.
#[test]
fn a_call_plays_while_the_user_is_asked_for_the_microphone() {
    let rig = rig();
    rig.lock().unwrap().asking = true;
    let a = audio(&rig);
    let mut events = a.take_events().unwrap();
    a.start_call(1);
    a.attach_microphone(Some(Arc::new(Frames::default())));
    until_blocking("the speaker", || open_output(&rig).is_some());
    nap(CHECK_EVERY * 2);
    let tried = rig.lock().unwrap().tried.clone();
    assert!(
        tried.iter().all(|(d, _)| *d == Direction::Output),
        "{tried:?}"
    );
    assert!(events.try_recv().is_err(), "nothing is wrong yet");
    rig.lock().unwrap().asking = false;
    until_blocking("the microphone", || open_input(&rig).is_some());
}
