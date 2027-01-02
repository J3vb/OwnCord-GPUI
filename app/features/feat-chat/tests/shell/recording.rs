//! Recording a voice message in a message box (UI-102).

use std::sync::Mutex;
use std::time::Duration;

use owncord_client::recorder::{MicFault, MicInput, MicState, MicStream, Sound};
use owncord_client::types::{ConnectionState, TerminalReason};

use super::uploads::{Rig, start};
use super::*;

/// A microphone whose sound and state the test sets.
#[derive(Default)]
pub(super) struct Mic(Mutex<Wire>);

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
        self.give(ms, 8_000);
    }

    fn give(&self, ms: usize, sample: i16) {
        let mut w = self.0.lock().unwrap();
        let sound = w.sound.as_mut().unwrap();
        for _ in 0..ms / 10 {
            sound(&[sample; 480]);
        }
    }

    fn set(&self, state: MicState) {
        self.0.lock().unwrap().state = Some(state);
    }

    fn is_open(&self) -> bool {
        self.0.lock().unwrap().open
    }
}

pub(super) fn with_mic(cx: &mut TestAppContext) -> (Rig, Arc<Mic>) {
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

    /// The window is given a frame, as the system does all the time.
    fn frame(&mut self) {
        self.vcx.update(|window, cx| window.simulate_next_frame(cx));
        self.vcx.run_until_parked();
    }

    fn connection(&mut self, state: &ConnectionState) {
        self.vcx.update(|_, cx| {
            let servers = self.models.read(cx).servers.clone();
            servers.update(cx, |s, cx| {
                s.set_state(session(), state);
                cx.notify();
            });
        });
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

    /// Opens the DM popup, with the keyboard in its message box.
    fn popup(&mut self) {
        self.vcx.update(|_, cx| {
            let dms = vec![fixtures::dm(70, "jonas", 9, "hey")];
            fixtures::set_dms(&self.models, session(), dms, cx);
            let navigator = self.models.read(cx).navigator.clone();
            navigator.update(cx, |n, cx| {
                n.open_dm_popup(ch(70));
                cx.notify();
            });
        });
        self.vcx.run_until_parked();
        let dock = self.vcx.read_entity(&self.shell, |s, _| s.dock().clone());
        self.vcx.update(|window, cx| {
            let composer = dock.read(cx).composer().clone();
            composer.focus(window, cx);
        });
        self.vcx.run_until_parked();
    }

    fn popup_text(&mut self) -> String {
        self.vcx.read_entity(&self.shell, |s, cx| {
            let dock = s.dock().read(cx);
            dock.composer().value(cx).to_string()
        })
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

/// Edge case: the user writes in another box when the recording gets full, or
/// when a slow microphone opens. The keyboard stays there, so nothing goes
/// out by a space.
#[gpui::test]
fn a_recording_leaves_the_keyboard_to_another_box(cx: &mut TestAppContext) {
    let (mut r, mic) = with_mic(cx);
    r.record(&mic, 2_000);
    r.popup();
    r.vcx.simulate_input("a");
    mic.hear(300_000);
    r.tick();
    assert!(!mic.is_open(), "it is full");
    r.vcx.simulate_input(" b");
    assert_eq!(r.popup_text(), "a b");
    assert_eq!(r.voices(), []);
    assert!(r.drawn("voice-bar-line"));
    // The popup lies over the end of the bar.
    r.vcx.simulate_keystrokes("escape");
    click(&mut r.vcx, "voice-bar-send");
    assert_eq!(r.voices().len(), 1);

    mic.set(MicState::Opening);
    click(&mut r.vcx, "voice-record");
    r.popup();
    mic.set(MicState::Open);
    mic.hear(2_000);
    r.tick();
    assert!(r.drawn("voice-bar"));
    r.vcx.simulate_input(" c");
    assert_eq!(r.popup_text(), "a b c");
    assert_eq!(r.voices().len(), 1);
}

/// Escape in the popup closes the popup, not a recording beside it.
#[gpui::test]
fn escape_elsewhere_keeps_the_recording(cx: &mut TestAppContext) {
    let (mut r, mic) = with_mic(cx);
    r.record(&mic, 2_000);
    r.popup();
    r.vcx.simulate_keystrokes("escape");
    assert!(!r.drawn("dm-popup"));
    assert!(r.drawn("voice-bar") && mic.is_open());
    r.vcx.simulate_keystrokes("escape");
    assert!(!r.drawn("voice-bar") && !mic.is_open());
}

/// The search gives the keyboard back to the recording, not to the box it
/// took the place of.
#[gpui::test]
fn the_search_gives_the_keyboard_back_to_the_recording(cx: &mut TestAppContext) {
    let (mut r, mic) = with_mic(cx);
    r.record(&mic, 2_000);
    r.vcx.simulate_keystrokes("ctrl-k escape");
    let shell = r.shell.clone();
    let in_box = (r.vcx).update(|w, cx| shell.read(cx).composer().is_focused(w, cx));
    assert!(!in_box);
    assert!(r.drawn("voice-bar") && mic.is_open());
}

/// Whatever gives the keyboard to the message box gives it to the recording
/// in its place: a reply, the end of an edit, a dropped file and a letter
/// typed over the chat.
#[gpui::test]
fn the_recording_gets_the_keyboard_of_its_box(cx: &mut TestAppContext) {
    let (mut r, mic) = with_mic(cx);
    r.record(&mic, 2_000);
    let id = r.reply();
    r.vcx.simulate_keystrokes("enter");
    let general = ch(fixtures::GENERAL);
    assert_eq!(r.voices(), [(general, 2_000, Some(id))]);

    r.record(&mic, 2_000);
    let me = (r.vcx).read_entity(&r.models, |m, cx| m.servers.read(cx).user(session()));
    let rows = fixtures::messages(fixtures::GENERAL, 12);
    let own = (rows.iter()).find(|r| Some(r.author) == me).unwrap();
    let shell = r.shell.clone();
    r.vcx.update(|window, cx| {
        shell.update(cx, |s, cx| {
            s.start_edit(own, window, cx);
            assert!(s.editing().is_some());
            s.cancel_edit(window, cx);
        });
    });
    r.vcx.simulate_keystrokes("enter");
    assert_eq!(r.voices().len(), 2);

    r.record(&mic, 2_000);
    r.drop_on("main-pane", &["/tmp/notes.txt"]);
    r.vcx.simulate_keystrokes("enter");
    assert_eq!(r.voices().len(), 3);

    r.record(&mic, 2_000);
    click(&mut r.vcx, "main-pane");
    r.vcx.simulate_input("a");
    r.vcx.run_until_parked();
    assert_eq!(r.text(), "", "the text is not on screen");
    r.vcx.simulate_keystrokes("enter");
    assert_eq!(r.voices().len(), 4);
}

/// The system gives silence instead of the microphone: the bar says so until
/// something is heard.
#[gpui::test]
fn a_microphone_that_gives_nothing_is_told(cx: &mut TestAppContext) {
    let (mut r, mic) = with_mic(cx);
    click(&mut r.vcx, "voice-record");
    mic.give(2_000, 0);
    r.tick();
    assert!(r.drawn("voice-bar") && !r.drawn("voice-bar-line"));
    mic.give(1_500, 0);
    r.tick();
    assert!(r.drawn("voice-bar-line"));
    assert!(!r.drawn("voice-bar-retry"));
    mic.hear(200);
    r.tick();
    assert!(!r.drawn("voice-bar-line"));
}

/// The microphone goes away in the middle: the box is back and says so.
#[gpui::test]
fn a_microphone_that_goes_away_gives_the_box_back(cx: &mut TestAppContext) {
    let (mut r, mic) = with_mic(cx);
    r.record(&mic, 2_000);
    mic.set(MicState::Failed(MicFault::Lost));
    r.tick();
    assert!(!r.drawn("voice-bar") && !mic.is_open());
    let lost = "The microphone was disconnected — the recording was discarded";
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
    assert!(!r.drawn("voice-record"), "a recording is a file");
    r.permission(3, true);
    r.policy(4, |p| p.max_upload_bytes = 0);
    assert!(!r.drawn("voice-record"));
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

/// Edge case: the window closes to the tray while it records. The microphone
/// closes, and the next window has the recording, to send or to discard.
#[gpui::test]
fn a_recording_outlives_a_closed_window(cx: &mut TestAppContext) {
    let (mut r, mic) = with_mic(cx);
    r.record(&mic, 2_000);
    let Rig {
        shell,
        models,
        up,
        sent,
        mut vcx,
    } = r;
    drop(shell);
    vcx.update(|w, _| w.remove_window());
    vcx.run_until_parked();
    assert!(!mic.is_open());

    let (shell, vcx) = super::reopen::reopen(cx, &models, size(px(1280.), px(720.)));
    let mut r = Rig {
        shell,
        models,
        up,
        sent,
        vcx,
    };
    assert!(r.drawn("voice-bar"));
    // It has the keyboard, as the box it is in place of would.
    r.vcx.simulate_keystrokes("enter");
    assert_eq!(r.voices(), [(ch(fixtures::GENERAL), 2_000, None)]);
}

/// Edge case: something takes the bar's place while it records, the page of a
/// session that ended or the settings. The microphone closes, and the bar has
/// the recording when it is back. A window without frames goes on.
#[gpui::test]
fn a_recording_ends_when_its_bar_is_out_of_sight(cx: &mut TestAppContext) {
    let (mut r, mic) = with_mic(cx);
    r.record(&mic, 2_000);
    for _ in 0..10 {
        r.tick();
        r.frame();
    }
    assert!(mic.is_open(), "the bar is there");

    r.connection(&ConnectionState::Terminal(TerminalReason::Banned));
    assert!(!r.drawn("voice-bar"));
    for _ in 0..10 {
        r.tick();
    }
    assert!(mic.is_open(), "no frames, as in a minimised window");
    for _ in 0..6 {
        r.tick();
        r.frame();
    }
    assert!(!mic.is_open());
    r.connection(&ConnectionState::Connected {
        attempt: owncord_client::types::AttemptId(1),
        restart_at: None,
    });
    assert!(r.drawn("voice-bar"));
    click(&mut r.vcx, "voice-bar-send");
    assert_eq!(r.voices().len(), 1);

    r.record(&mic, 2_000);
    let navigator = r.vcx.update(|_, cx| r.models.read(cx).navigator.clone());
    r.vcx.update(|_, cx| {
        navigator.update(cx, |n, cx| {
            n.open_settings(owncord_viewmodel::SettingsTab::ALL[0]);
            cx.notify();
        });
    });
    r.tick();
    assert!(!mic.is_open());
    assert!(r.drawn("voice-bar"));
}
