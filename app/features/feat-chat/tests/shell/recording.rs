//! Recording a voice message in a message box (UI-102).

use std::sync::Mutex;
use std::time::Duration;

use owncord_client::recorder::{MicFault, MicInput, MicState, MicStream, Sound};

use super::uploads::{Rig, start};
use super::*;

/// A microphone whose sound and state the test sets.
#[derive(Default)]
struct Mic(Mutex<Wire>);

#[derive(Default)]
struct Wire {
    sound: Option<Sound>,
    state: Option<MicState>,
    opened: usize,
    open: bool,
}

struct Stream(Arc<Mic>);

struct Input(Arc<Mic>);

impl MicInput for Input {
    fn open(&self, sound: Sound) -> Box<dyn MicStream> {
        let mut w = self.0.0.lock().unwrap();
        w.sound = Some(sound);
        w.opened += 1;
        w.open = true;
        Box::new(Stream(Arc::clone(&self.0)))
    }
}

impl MicStream for Stream {
    fn state(&self) -> MicState {
        self.0.0.lock().unwrap().state.unwrap_or(MicState::Open)
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        self.0.0.lock().unwrap().open = false;
    }
}

impl Mic {
    fn hear(&self, ms: usize) {
        let mut w = self.0.lock().unwrap();
        let sound = w.sound.as_mut().unwrap();
        for _ in 0..ms / 10 {
            sound(&[8_000; 480]);
        }
    }

    fn set(&self, state: MicState) {
        self.0.lock().unwrap().state = Some(state);
    }

    fn is_open(&self) -> bool {
        self.0.lock().unwrap().open
    }
}

fn with_mic(cx: &mut TestAppContext) -> (Rig, Arc<Mic>) {
    let mic = Arc::new(Mic::default());
    let input = Arc::new(Input(Arc::clone(&mic)));
    cx.update(|cx| owncord_services::init_recording(input, cx));
    (start(cx), mic)
}

impl Rig {
    fn tick(&mut self) {
        self.vcx
            .executor()
            .advance_clock(Duration::from_millis(100));
        self.vcx.run_until_parked();
    }

    /// Presses the microphone and speaks for `ms`.
    fn record(&mut self, mic: &Mic, ms: usize) {
        click(&mut self.vcx, "voice-record");
        mic.hear(ms);
        self.tick();
        assert!(self.drawn("voice-bar"));
    }

    fn voices(&self) -> Vec<(ChannelId, u32, Option<MessageId>)> {
        self.up.with(|s| s.voices.clone())
    }

    fn reply(&mut self) -> MessageId {
        let row = fixtures::messages(fixtures::GENERAL, 12)[11].clone();
        let shell = self.shell.clone();
        self.vcx
            .update(|window, cx| shell.update(cx, |s, cx| s.start_reply(&row, window, cx)));
        self.vcx.run_until_parked();
        row.server_id().unwrap()
    }
}

/// The bar takes the box's place, the text stays, and the message answers
/// what the box was answering.
#[gpui::test]
fn a_recording_is_sent_beside_the_text(cx: &mut TestAppContext) {
    let (mut r, mic) = with_mic(cx);
    r.vcx.simulate_input("not yet");
    let id = r.reply();
    mic.set(MicState::Opening);
    click(&mut r.vcx, "voice-record");
    r.tick();
    assert!(!r.drawn("voice-bar"), "not before the microphone runs");
    mic.set(MicState::Open);
    mic.hear(2_000);
    r.tick();
    assert!(r.drawn("voice-bar"));
    assert!(!r.drawn("voice-record"));
    r.vcx.simulate_keystrokes("enter");
    assert!(!r.drawn("voice-bar"));
    assert!(!mic.is_open());
    let channel = ch(fixtures::GENERAL);
    assert_eq!(r.voices(), [(channel, 2_000, Some(id))]);
    assert_eq!(r.text(), "not yet");
    r.vcx.simulate_input("!");
    assert_eq!(r.text(), "not yet!", "the box has the keyboard again");

    r.record(&mic, 1_500);
    click(&mut r.vcx, "voice-bar-send");
    assert_eq!(
        r.voices()[1],
        (channel, 1_500, None),
        "the reply is used up"
    );
}

/// A slip, the trash button, Escape and another channel all drop it and
/// close the microphone.
#[gpui::test]
fn a_recording_that_is_not_wanted_closes_the_microphone(cx: &mut TestAppContext) {
    let (mut r, mic) = with_mic(cx);
    r.record(&mic, 500);
    click(&mut r.vcx, "voice-bar-send");
    assert_eq!(
        r.error().as_deref(),
        Some("That recording was too short to send")
    );
    assert!(!mic.is_open());

    r.record(&mic, 2_000);
    assert_eq!(r.error(), None, "the old line went");
    click(&mut r.vcx, "voice-bar-discard");
    assert!(!r.drawn("voice-bar") && !mic.is_open());

    r.record(&mic, 2_000);
    r.vcx.simulate_keystrokes("escape");
    assert!(!r.drawn("voice-bar") && !mic.is_open());

    // Before the microphone runs, too.
    mic.set(MicState::Opening);
    click(&mut r.vcx, "voice-record");
    assert!(mic.is_open());
    r.vcx.simulate_keystrokes("escape");
    assert!(!mic.is_open());

    mic.set(MicState::Open);
    r.record(&mic, 2_000);
    let shell = r.shell.clone();
    r.vcx
        .update(|_, cx| shell.update(cx, |s, cx| s.select_channel(ch(2), cx)));
    assert!(!r.drawn("voice-bar") && !mic.is_open());
    assert_eq!(r.voices(), []);
}

/// The microphone goes away in the middle: the box is back and says so.
#[gpui::test]
fn a_microphone_that_goes_away_gives_the_box_back(cx: &mut TestAppContext) {
    let (mut r, mic) = with_mic(cx);
    r.record(&mic, 2_000);
    mic.set(MicState::Failed(MicFault::Lost));
    r.tick();
    assert!(!r.drawn("voice-bar") && !mic.is_open());
    let lost = "The microphone was disconnected, so the recording was discarded";
    assert_eq!(r.error().as_deref(), Some(lost));
    mic.set(MicState::Failed(MicFault::Missing));
    click(&mut r.vcx, "voice-record");
    r.tick();
    assert_eq!(r.error().as_deref(), Some("No microphone was found"));
    mic.set(MicState::Failed(MicFault::Refused));
    click(&mut r.vcx, "voice-record");
    r.tick();
    let refused = "Microphone access was denied — allow it in your system settings and try again";
    assert_eq!(r.error().as_deref(), Some(refused));
}

/// What cannot go out now is kept: Retry sends it once it can.
#[gpui::test]
fn a_recording_that_is_refused_stays_in_the_bar(cx: &mut TestAppContext) {
    let (mut r, mic) = with_mic(cx);
    r.up.with(|s| s.reject = true);
    r.record(&mic, 2_000);
    r.vcx.simulate_keystrokes("space");
    assert!(r.drawn("voice-bar-line"));
    assert!(!mic.is_open(), "it records no longer");
    r.up.with(|s| s.reject = false);
    click(&mut r.vcx, "voice-bar-send");
    assert!(!r.drawn("voice-bar"));
    assert_eq!(r.voices().len(), 1);

    // Over the server's size limit no retry helps.
    r.policy(1, |p| p.max_upload_bytes = 100);
    r.record(&mic, 2_000);
    click(&mut r.vcx, "voice-bar-send");
    assert!(r.drawn("voice-bar-line"));
    r.vcx.simulate_keystrokes("enter");
    assert_eq!(r.voices().len(), 1);
    r.vcx.simulate_keystrokes("escape");
    assert!(!r.drawn("voice-bar"));
}

/// Without the right to attach files, or on a server that takes no such file,
/// nothing is recorded.
#[gpui::test]
fn no_recording_where_it_could_not_be_sent(cx: &mut TestAppContext) {
    let (mut r, mic) = with_mic(cx);
    r.policy(1, |p| p.blocked_extensions = vec!["ogg".into()]);
    click(&mut r.vcx, "voice-record");
    let refused = "This server doesn't accept voice messages in this format (.ogg)";
    assert_eq!(r.error().as_deref(), Some(refused));
    r.permission(2, false);
    click(&mut r.vcx, "voice-record");
    assert!(r.error().is_some());
    assert_eq!(mic.0.lock().unwrap().opened, 0);
}

/// The settings can take the microphone out of the message box.
#[gpui::test]
fn the_microphone_can_be_hidden(cx: &mut TestAppContext) {
    let (mut r, _mic) = with_mic(cx);
    assert!(r.drawn("voice-record"));
    let bar = feat_chat::ChatBar {
        voice: false,
        ..feat_chat::ChatBar::default()
    };
    r.vcx.update(|_, cx| bar.set(cx));
    r.vcx.run_until_parked();
    assert!(!r.drawn("voice-record"));
}
