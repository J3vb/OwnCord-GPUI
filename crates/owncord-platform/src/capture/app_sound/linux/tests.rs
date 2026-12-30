//! The capture against a sound server that is a thread of the test.

use std::ffi::CStr;
use std::io::Write as _;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;

use pulseaudio::protocol::{self, ClientInfo, PulseError};

use super::super::{AppId, BLOCK, Block, RATE};
use super::select::tests::{client, stream};
use super::*;

const QUICK: Timing = Timing {
    hello: Duration::from_millis(500),
    list: Duration::from_millis(40),
    connect: Duration::from_millis(100),
};

fn at<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Debug, PartialEq, Clone, Copy)]
enum Seen {
    /// A stream is recorded.
    Record(u32),
    /// A channel is given up.
    GiveUp(u32),
}

struct Scene {
    /// Its output, its number, its client and the tone it plays.
    streams: Vec<(u32, u32, u32, f32)>,
    clients: Vec<ClientInfo>,
    seen: Vec<Seen>,
    /// A channel to end from the server's side.
    kill: Option<u32>,
    /// One for each connection: set, the server is gone.
    connections: Vec<Arc<AtomicBool>>,
    /// The other side closed its connection.
    closed: bool,
    /// It tells nobody what plays.
    secret: bool,
    /// The stream whose recording is answered without an output.
    odd: Option<u32>,
    /// The source it links the next recordings to.
    source: Option<&'static CStr>,
}

type Shared = Arc<Mutex<Scene>>;

/// A server with firefox (client 1), this app's own call (2) and mpv (3).
fn scene(streams: &[(u32, u32, u32, f32)]) -> Shared {
    let ours = format!("cpal-pulseaudio-{}", std::process::id());
    Arc::new(Mutex::new(Scene {
        streams: streams.to_vec(),
        clients: vec![
            client(1, "firefox", &[(c"application.process.id", "4000001")]),
            client(2, &ours, &[]),
            client(3, "mpv", &[(c"application.process.binary", "mpv")]),
        ],
        seen: Vec::new(),
        kill: None,
        connections: Vec::new(),
        closed: false,
        secret: false,
        odd: None,
        source: Some(c"main.monitor"),
    }))
}

fn answer(
    scene: &Shared,
    socket: &mut UnixStream,
    open: &mut BTreeMap<u32, (f32, u32)>,
    number: u32,
    command: Command,
) {
    let v = MAX_VERSION;
    let mut scene = at(scene);
    let done = match command {
        Command::Auth(_) => {
            let reply = AuthReply {
                version: v,
                ..AuthReply::default()
            };
            protocol::write_reply_message(socket, number, &reply, v)
        }
        Command::SetClientName(_) => {
            let reply = SetClientNameReply { client_id: 1 };
            protocol::write_reply_message(socket, number, &reply, v)
        }
        Command::GetSinkInputInfoList if scene.secret => {
            protocol::write_error(socket, number, &PulseError::AccessDenied)
        }
        Command::GetSinkInputInfoList => {
            let streams = scene.streams.iter();
            let list: SinkInputInfoList = streams
                .map(|&(output, index, client, _)| stream(index, output, client, &[]))
                .collect();
            protocol::write_reply_message(socket, number, &list, v)
        }
        Command::GetClientInfoList => {
            protocol::write_reply_message(socket, number, &scene.clients, v)
        }
        Command::CreateRecordStream(params) => {
            assert_eq!(params.sample_spec, SOUND);
            assert!(params.flags.adjust_latency);
            assert_eq!(params.buffer_attr.fragment_size, server::PIECE);
            let stream = params.direct_on_input_index.unwrap();
            let tone = scene.streams.iter().find(|s| s.1 == stream).unwrap().3;
            let channel = u32::try_from(scene.seen.len()).unwrap() + 1;
            open.insert(channel, (tone, 0));
            scene.seen.push(Seen::Record(stream));
            let reply = CreateRecordStreamReply {
                channel,
                stream_index: channel,
                sample_spec: params.sample_spec,
                channel_map: params.channel_map,
                sink_index: if scene.odd == Some(stream) {
                    u32::MAX
                } else {
                    0
                },
                sink_name: scene.source.map(CStr::to_owned),
                ..CreateRecordStreamReply::default()
            };
            protocol::write_reply_message(socket, number, &reply, v)
        }
        Command::DeleteRecordStream(channel) => {
            open.remove(&channel);
            scene.seen.push(Seen::GiveUp(channel));
            protocol::write_ack_message(socket, number)
        }
        _ => Ok(()),
    };
    done.unwrap();
}

fn tone(hz: f32, from: u32) -> Vec<u8> {
    (from..from + 480)
        .flat_map(|n| {
            let t = n as f32 / RATE as f32;
            let sample = ((t * hz * std::f32::consts::TAU).sin() * 8000.0) as i16;
            [sample.to_le_bytes(), sample.to_le_bytes()].concat()
        })
        .collect()
}

fn play(scene: &Shared, socket: UnixStream, gone: &AtomicBool) {
    let mut wire = Wire::new(socket).unwrap();
    let mut open = BTreeMap::new();
    let mut next = Instant::now();
    while !gone.load(Ordering::Acquire) {
        let kill = at(scene).kill.take();
        if let Some(channel) = kill {
            open.remove(&channel);
            let command = Command::RecordStreamKilled(channel);
            protocol::write_command_message(&mut wire.socket, 0, &command, MAX_VERSION).unwrap();
        }
        match wire.next(next) {
            Err(_) => {
                at(scene).closed = true;
                return;
            }
            Ok(Some(packet)) => {
                if let Some((number, command)) = packet.command(MAX_VERSION) {
                    answer(scene, &mut wire.socket, &mut open, number, command);
                }
            }
            Ok(None) => {}
        }
        if Instant::now() >= next {
            next += TICK;
            for (&channel, (hz, from)) in &mut open {
                let bytes = tone(*hz, *from);
                *from += 480;
                if protocol::write_memblock(&mut wire.socket, channel, &bytes, 0).is_err() {
                    at(scene).closed = true;
                    return;
                }
            }
        }
    }
}

struct Running {
    stop: Arc<Stop>,
    blocks: Arc<Mutex<Vec<Block>>>,
    started: Arc<AtomicBool>,
    thread: Option<JoinHandle<Result<(), SoundProblem>>>,
}

fn start(scene: &Shared, target: Target) -> Running {
    let scene = Arc::clone(scene);
    let connect = move || {
        let (ours, theirs) = UnixStream::pair()?;
        let gone = Arc::new(AtomicBool::new(false));
        at(&scene).connections.push(Arc::clone(&gone));
        let scene = Arc::clone(&scene);
        std::thread::spawn(move || play(&scene, theirs, &gone));
        Ok(ours)
    };
    let stop = Arc::new(Stop::default());
    let blocks: Arc<Mutex<Vec<Block>>> = Arc::default();
    let started = Arc::new(AtomicBool::new(false));
    let (theirs, all, begun) = (stop.clone(), blocks.clone(), started.clone());
    let mut sink: Sink = Box::new(move |event| match event {
        Event::Started => assert!(!begun.swap(true, Ordering::AcqRel)),
        Event::Sound(block) => {
            assert!(begun.load(Ordering::Acquire));
            at(&all).push(*block);
        }
        Event::Ended(_) => panic!("`Capture` says that"),
    });
    let thread = std::thread::spawn(move || run_with(QUICK, connect, &target, &theirs, &mut sink));
    Running {
        stop,
        blocks,
        started,
        thread: Some(thread),
    }
}

impl Running {
    fn end(&mut self) -> Result<(), SoundProblem> {
        self.stop.stop();
        self.thread.take().unwrap().join().unwrap()
    }

    /// The last `n` blocks.
    fn last(&self, n: usize) -> Vec<i16> {
        let blocks = at(&self.blocks);
        blocks[blocks.len().saturating_sub(n)..].concat()
    }

    fn blocks(&self) -> usize {
        at(&self.blocks).len()
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.stop.stop();
    }
}

fn pause(ms: u64) {
    Stop::default().wait(Duration::from_millis(ms));
}

fn until(what: &str, mut done: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(10);
    while !done() {
        assert!(Instant::now() < end, "never: {what}");
        pause(5);
    }
}

/// How loud `hz` is on the left (Goertzel).
fn loudness(samples: &[i16], hz: f32) -> f32 {
    let w = std::f32::consts::TAU * hz / RATE as f32;
    let (mut re, mut im) = (0.0, 0.0);
    for (n, [left, _]) in samples.as_chunks::<2>().0.iter().enumerate() {
        re += f32::from(*left) * (w * n as f32).cos();
        im += f32::from(*left) * (w * n as f32).sin();
    }
    (re * re + im * im).sqrt() / (samples.len() / 2) as f32
}

fn seen(scene: &Shared) -> Vec<Seen> {
    at(scene).seen.clone()
}

fn mpv() -> Target {
    Target::App(AppId {
        process: 0,
        program: "program mpv".into(),
    })
}

#[test]
fn the_others_are_recorded_and_added_up() {
    // Also on another output; this app's own stream is not.
    let scene = scene(&[
        (1, 10, 2, 1000.0),
        (1, 11, 1, 400.0),
        (1, 12, 3, 600.0),
        (2, 13, 3, 2000.0),
    ]);
    let mut run = start(&scene, Target::Everything);
    until("both play", || {
        let last = run.last(20);
        let all = [400.0, 600.0, 2000.0];
        last.len() == 20 * BLOCK && all.iter().all(|hz| loudness(&last, *hz) > 500.0)
    });
    let all = [Seen::Record(11), Seen::Record(12), Seen::Record(13)];
    assert_eq!(seen(&scene), all);
    assert!(loudness(&run.last(20), 1000.0) < 50.0);
    assert_eq!(run.end(), Ok(()));
    until("the connection is closed", || at(&scene).closed);
}

#[test]
fn an_app_is_followed_over_its_streams_and_gives_silence_without_one() {
    let scene = scene(&[(1, 11, 1, 400.0), (1, 13, 3, 600.0)]);
    let run = start(&scene, mpv());
    until("the first", || !seen(&scene).is_empty());
    at(&scene).streams.push((1, 14, 3, 800.0));
    until("the next song", || seen(&scene).len() == 2);
    assert_eq!(seen(&scene), [Seen::Record(13), Seen::Record(14)]);
    at(&scene).streams.truncate(1);
    until("both are given up", || seen(&scene).len() == 4);
    let before = run.blocks();
    until("silence", || {
        run.blocks() > before + 20 && run.last(10).iter().all(|s| *s == 0)
    });
}

#[test]
fn a_window_gives_only_its_app() {
    let scene = scene(&[(1, 11, 1, 400.0), (1, 13, 3, 600.0)]);
    let target = Target::Window {
        window: 0,
        process: 4_000_001,
    };
    let _run = start(&scene, target);
    until("the first", || !seen(&scene).is_empty());
    pause(150);
    assert_eq!(seen(&scene), [Seen::Record(11)]);
}

#[test]
fn an_app_that_is_not_there_ends_the_capture() {
    let scene = scene(&[(1, 11, 1, 400.0)]);
    let mut run = start(&scene, mpv());
    let end = run.thread.take().unwrap().join().unwrap();
    assert_eq!(end, Err(SoundProblem::Gone));
    assert!(!run.started.load(Ordering::Acquire));
}

#[test]
fn a_stream_that_moves_to_another_output_is_recorded_on() {
    let scene = scene(&[(1, 11, 1, 400.0)]);
    let _run = start(&scene, Target::Everything);
    until("the first", || !seen(&scene).is_empty());
    at(&scene).streams[0].0 = 2;
    pause(150);
    assert_eq!(seen(&scene), [Seen::Record(11)]);
}

#[test]
fn a_recording_the_server_ends_is_started_again() {
    let scene = scene(&[(1, 11, 1, 400.0)]);
    let _run = start(&scene, Target::Everything);
    until("the first", || !seen(&scene).is_empty());
    at(&scene).kill = Some(1);
    until("the second", || seen(&scene).len() == 2);
    assert_eq!(seen(&scene), [Seen::Record(11); 2]);
}

/// Edge case: the stream ended before the recording was linked, and the server
/// took the default microphone in its place.
#[test]
fn a_recording_that_got_the_microphone_is_given_up() {
    let scene = scene(&[(1, 11, 1, 400.0)]);
    at(&scene).source = Some(c"alsa_input.usb-mic");
    let run = start(&scene, Target::Everything);
    until("it is given up twice", || seen(&scene).len() >= 4);
    let first = seen(&scene)[..2].to_vec();
    assert_eq!(first, [Seen::Record(11), Seen::GiveUp(1)]);
    assert!(at(&run.blocks).iter().flatten().all(|s| *s == 0));
    // The next try is linked to what the stream plays into.
    at(&scene).source = Some(c"main.monitor");
    until("sound", || run.last(3).iter().any(|s| *s != 0));
}

#[test]
fn an_answer_that_cannot_be_read_leaves_out_only_that_stream() {
    let scene = scene(&[(1, 11, 1, 400.0), (1, 13, 3, 600.0)]);
    at(&scene).odd = Some(11);
    let run = start(&scene, Target::Everything);
    until("the other plays", || {
        let last = run.last(20);
        last.len() == 20 * BLOCK && loudness(&last, 600.0) > 500.0
    });
    // Channel 1 is the one that was made for it.
    let all = [Seen::Record(11), Seen::GiveUp(1), Seen::Record(13)];
    assert_eq!(seen(&scene)[..3], all);
    assert!(loudness(&run.last(20), 400.0) < 50.0);
    assert_eq!(at(&scene).connections.len(), 1);
}

#[test]
fn a_server_that_restarts_leaves_a_gap_of_silence() {
    let scene = scene(&[(1, 11, 1, 400.0)]);
    let run = start(&scene, Target::Everything);
    let heard = || {
        let last = run.last(10);
        last.len() == 10 * BLOCK && loudness(&last, 400.0) > 500.0
    };
    until("sound", heard);
    let before = run.blocks();
    at(&scene).connections[0].store(true, Ordering::Release);
    until("silence", || run.last(3).iter().all(|s| *s == 0));
    assert!(run.blocks() > before);
    until("sound again", || seen(&scene).len() == 2 && heard());
}

#[test]
fn no_server_at_the_start_ends_the_capture() {
    let (stop, mut sink): (_, Sink) = (Stop::default(), Box::new(|_| panic!("nothing to tell")));
    let none = || Err(io::ErrorKind::NotFound.into());
    let end = run_with(QUICK, none, &Target::Everything, &stop, &mut sink);
    assert_eq!(end, Err(SoundProblem::Unsupported));
}

/// Edge case: a share that can never start says so.
#[test]
fn a_server_that_lists_nothing_at_the_start_ends_the_capture() {
    let scene = scene(&[(1, 11, 1, 400.0)]);
    at(&scene).secret = true;
    let mut run = start(&scene, Target::Everything);
    let end = run.thread.take().unwrap().join().unwrap();
    assert_eq!(end, Err(SoundProblem::Unsupported));
    assert!(!run.started.load(Ordering::Acquire));
}

#[test]
fn a_server_that_hangs_does_not_keep_a_stop_waiting() {
    let (ours, mut theirs) = UnixStream::pair().unwrap();
    // Half a packet, then nothing.
    theirs.write_all(&[0; 7]).unwrap();
    let mut once = Some(ours);
    let stop = Arc::new(Stop::default());
    let same = Arc::clone(&stop);
    let thread = std::thread::spawn(move || {
        let connect = move || once.take().ok_or_else(|| io::ErrorKind::NotFound.into());
        let mut sink: Sink = Box::new(|_| {});
        let patient = Timing {
            hello: Duration::from_secs(60),
            ..QUICK
        };
        run_with(patient, connect, &Target::Everything, &same, &mut sink)
    });
    pause(50);
    let start = Instant::now();
    stop.stop();
    assert_eq!(thread.join().unwrap(), Ok(()));
    assert!(start.elapsed() < Duration::from_secs(20));
}
