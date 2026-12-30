//! The sound of a call and of the app on a real PulseAudio: a microphone that
//! sends its sound in large pieces is heard, another output chosen in a call
//! takes over, and app sounds play beside the call and each other.

#![cfg(target_os = "linux")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

use std::collections::HashSet;
use std::os::unix::net::UnixStream;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use owncord_testutil::{needs, until_blocking};
use owncord_voice::audio::{AudioIo, FRAME, FrameSink, SAMPLE_RATE, SoundOutput, SystemAudio};
use owncord_voice_api::{AudioProcessing, DeviceKind, DeviceSelection, Sensitivity};

struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Set in the program that has a PulseAudio of its own.
const INSIDE: &str = "OWNCORD_TEST_INSIDE_PULSEAUDIO";

/// Starts a PulseAudio of its own and this test once more, against it: a
/// program finds its sound server through the environment it starts with.
#[test]
fn calls_and_app_sounds_work_on_pulseaudio() {
    if std::env::var_os(INSIDE).is_some() {
        return on_this_pulseaudio();
    }
    let place = std::env::temp_dir().join(format!("oc-pulse-{}", std::process::id()));
    std::fs::create_dir_all(&place).unwrap();
    let socket = place.join("native");
    let native = format!(
        "module-native-protocol-unix auth-anonymous=1 socket={}",
        socket.display()
    );
    let pulse = Command::new("pulseaudio")
        .args(["-n", "--daemonize=no", "--use-pid-file=no"])
        .args(["--exit-idle-time=-1", "--disable-shm=yes"])
        .args(["-L", &native])
        .args(["-L", "module-null-sink sink_name=speakers"])
        .args(["-L", "module-null-sink sink_name=headset"])
        // Gives its sound in one large piece every two seconds, of which we
        // keep the last part.
        .args(["-L", "module-sine-source source_name=mic frequency=440"])
        .env("HOME", &place)
        .env("XDG_RUNTIME_DIR", &place)
        .stderr(Stdio::null())
        .spawn();
    let Some(pulse) = needs("PulseAudio", pulse.ok()) else {
        return;
    };
    let pulse = Running(pulse);
    until_blocking("PulseAudio", || UnixStream::connect(&socket).is_ok());
    let server = format!("unix:{}", socket.display());
    let defaults = [
        ["set-default-sink", "speakers"],
        ["set-default-source", "mic"],
    ];
    for set in defaults {
        until_blocking(set[1], || {
            let set = Command::new("pactl")
                .args(set)
                .env("PULSE_SERVER", &server)
                .stderr(Stdio::null())
                .status();
            set.unwrap().success()
        });
    }
    let inner = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "calls_and_app_sounds_work_on_pulseaudio"])
        .arg("--nocapture")
        .env("PULSE_SERVER", &server)
        .env(INSIDE, "1")
        .status();
    drop(pulse);
    let _ = std::fs::remove_dir_all(&place);
    assert!(inner.unwrap().success(), "see above");
}

#[derive(Default)]
struct Heard(AtomicUsize);

impl FrameSink for Heard {
    fn capture(&self, frame: &[i16; FRAME]) {
        if frame.iter().any(|s| *s != 0) {
            self.0.fetch_add(1, Ordering::Relaxed);
        }
    }
}

/// The output that each output stream is on.
fn playing_on() -> Vec<String> {
    let listed = Command::new("pactl")
        .args(["list", "short", "sink-inputs"])
        .output();
    let listed = String::from_utf8(listed.unwrap().stdout).unwrap();
    let on = |line: &str| line.split('\t').nth(1).map(str::to_owned);
    listed.lines().filter_map(on).collect()
}

fn on_this_pulseaudio() {
    let audio = SystemAudio::new();
    // A tone is no voice, which the gate waits for.
    audio.set_processing(&AudioProcessing {
        sensitivity: Sensitivity::Manual(100),
        ..AudioProcessing::default()
    });
    let heard = Arc::new(Heard::default());
    audio.start_call(1);
    audio.attach_microphone(Some(heard.clone()));
    until_blocking("the call's output", || playing_on().len() == 1);
    let speakers = playing_on();
    until_blocking("the microphone", || heard.0.load(Ordering::Relaxed) > 15);

    let headset = (audio.devices().into_iter())
        .find(|d| d.kind == DeviceKind::AudioOutput && !d.is_default)
        .expect("two outputs");
    audio.select(&DeviceSelection {
        output: Some(headset.id),
        ..DeviceSelection::default()
    });
    until_blocking("the call on the headset", || {
        let now = playing_on();
        now.len() == 1 && now != speakers
    });

    let sounds = SoundOutput::new();
    for beside in 1..4 {
        let long = vec![0.1; SAMPLE_RATE as usize * 60];
        sounds.play(Box::new(move || long.into()), None);
        until_blocking("one more sound", || playing_on().len() == beside + 1);
    }
    let outputs: HashSet<String> = playing_on().into_iter().collect();
    assert_eq!(outputs.len(), 2, "the sounds play on the default output");
}
