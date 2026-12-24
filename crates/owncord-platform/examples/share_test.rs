//! Tries the screen share pipeline by hand (`docs/architecture/screen-share.md` section 9,
//! step 2): shares a screen a few times, writes the video of each round and
//! says how it went. Nothing is sent anywhere.
//!
//! It asks which screen; `share_test <screen> [seconds]` asks nothing.
#![allow(
    clippy::print_stdout,
    clippy::unwrap_used,
    reason = "a test program with a terminal"
)]

use std::fmt::Write as _;
use std::fs::File;
use std::io::{BufWriter, Write as _};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::mpsc::{RecvTimeoutError, sync_channel};
use std::time::{Duration, Instant};

use owncord_platform::screen::{
    Encoded, Event, Method, Output, Request, Shape, Share, Size, Source, SourceId, Started, sources,
};

struct Round {
    file: &'static str,
    about: &'static str,
    shape: Shape,
    method: Method,
    priority: bool,
    /// What it changes to after each third, with a keyframe.
    changes: [Option<Shape>; 2],
}

const fn shape(width: u32, height: u32, fps: u32, bitrate: u32) -> Shape {
    Shape {
        max: Size { width, height },
        fps,
        bitrate,
    }
}

const HD: Shape = shape(1920, 1080, 60, 9_000_000);

const ROUNDS: [Round; 5] = [
    Round {
        file: "1-normal",
        about: "1080p, 60 a second",
        shape: HD,
        method: Method::Auto,
        priority: true,
        changes: [None, None],
    },
    Round {
        file: "2-no-priority",
        about: "the same without asking the card for priority",
        shape: HD,
        method: Method::Auto,
        priority: false,
        changes: [None, None],
    },
    Round {
        file: "3-other-capture",
        about: "the same with Windows' older way to capture",
        shape: HD,
        method: Method::Duplication,
        priority: true,
        changes: [None, None],
    },
    Round {
        file: "4-full-size",
        about: "as large as the encoder takes, 60 a second",
        shape: shape(3840, 2160, 60, 15_000_000),
        method: Method::Auto,
        priority: true,
        changes: [None, None],
    },
    Round {
        file: "5-changes",
        about: "a keyframe and a lower bit rate, then 720p at 30",
        shape: HD,
        method: Method::Auto,
        priority: true,
        changes: [
            Some(shape(1920, 1080, 60, 2_500_000)),
            Some(shape(1280, 720, 30, 2_500_000)),
        ],
    },
];

/// Everything a round gave.
#[derive(Default)]
struct Taken {
    started: Vec<Started>,
    pictures: Vec<Picture>,
    end: Option<String>,
    cpu: Option<Duration>,
    /// How long it really ran, and until when.
    length: Duration,
    over: Option<Instant>,
    hung: bool,
}

/// What the share tells, for this thread.
enum Told {
    Started(Started),
    Video(Encoded),
    Ended(String),
}

/// What stays of a picture once its video is written.
struct Picture {
    came: Instant,
    after: Duration,
    encoding: Duration,
    shown: Instant,
    bytes: usize,
    key: bool,
    repeat: bool,
    skipped: u64,
    captured: u64,
}

/// Where the log goes: the folder of the test that runs.
static LOG: Mutex<Option<File>> = Mutex::new(None);

fn log_file() -> std::sync::MutexGuard<'static, Option<File>> {
    LOG.lock().unwrap()
}

struct Log;

impl std::io::Write for Log {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        log_file()
            .as_mut()
            .map_or(Ok(data.len()), |file| file.write(data))
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn main() -> std::io::Result<()> {
    // For every thread: the capture tells there why something failed.
    tracing_subscriber::fmt()
        .with_ansi(false)
        .with_max_level(tracing_subscriber::filter::LevelFilter::DEBUG)
        .with_writer(|| Log)
        .init();
    let mut args = std::env::args().skip(1);
    let picked = args.next().and_then(|a| a.parse::<usize>().ok());
    let seconds = args.next().and_then(|a| a.parse().ok()).unwrap_or(15);
    let round = Duration::from_secs(seconds);

    println!("OwnCord screen share test. Nothing is sent anywhere.\n");
    let screens = match sources() {
        Ok(all) => all
            .into_iter()
            .filter(|s| matches!(s.id, SourceId::Screen { .. }))
            .collect(),
        Err(e) => {
            println!("This computer cannot share a screen: {e}.");
            Vec::new()
        }
    };
    if screens.is_empty() {
        println!("No screens found.");
        return pause(picked.is_none());
    }
    if let Some(picked) = picked {
        let screen = screens.get(picked.saturating_sub(1)).unwrap();
        return run(screen, "started from a command line", round);
    }
    loop {
        for (n, screen) in screens.iter().enumerate() {
            println!("  {}  {}", n + 1, describe(screen));
        }
        let answer = ask("\nWhich screen? Type its number, or nothing to stop:")?;
        if answer.is_empty() {
            return Ok(());
        }
        let Some(screen) = answer
            .parse::<usize>()
            .ok()
            .and_then(|n| screens.get(n.checked_sub(1)?))
        else {
            println!("There is no such screen.\n");
            continue;
        };
        let doing = ask("What is on it? For example: nothing, or a game's name:")?;
        println!("\nGo to that screen now. The test starts in 10 seconds");
        println!(
            "and takes about {} seconds. Something should move all the time.",
            ROUNDS.len() as u64 * (seconds + 2)
        );
        std::thread::park_timeout(Duration::from_secs(10));
        run(screen, &doing, round)?;
        println!();
    }
}

fn describe(screen: &Source) -> String {
    let Size { width, height } = screen.size;
    let rate = screen
        .refresh
        .map_or(String::new(), |r| format!(", {r} a second"));
    format!("Screen {}: {width} x {height}{rate}", screen.number)
}

fn ask(question: &str) -> std::io::Result<String> {
    println!("{question}");
    let mut answer = String::new();
    std::io::stdin().read_line(&mut answer)?;
    Ok(answer.trim().to_owned())
}

/// Keeps a window that was opened for the program from closing at once.
fn pause(wait: bool) -> std::io::Result<()> {
    if wait {
        ask("Press Enter to close.")?;
    }
    Ok(())
}

/// A new folder beside the program, or where it was started.
fn folder() -> std::io::Result<PathBuf> {
    let program = std::env::current_exe()?;
    let beside = program.parent().unwrap_or(Path::new("."));
    for n in 1..1000 {
        let folder = beside.join(format!("share-test-{n}"));
        match std::fs::create_dir(&folder) {
            Ok(()) => return Ok(folder),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    Err(std::io::ErrorKind::AlreadyExists.into())
}

fn run(screen: &Source, doing: &str, length: Duration) -> std::io::Result<()> {
    let folder = folder()?;
    *log_file() = Some(std::fs::File::create(folder.join("log.txt"))?);

    let mut report = format!("{}\nOn it: {doing}\n", describe(screen));
    for round in &ROUNDS {
        let name = format!("\n{}: {}\n", round.file, round.about);
        print!("{name}");
        report += &name;
        tracing::info!(round.file, "round");
        let taken = share(screen, round, length, &folder)?;
        let text = summary(&taken);
        print!("{text}");
        report += &text;
        // The card gets its breath back.
        std::thread::park_timeout(Duration::from_secs(1));
    }
    std::fs::write(folder.join("report.txt"), report)?;
    println!("\nDone. Everything is in {}", folder.display());
    Ok(())
}

fn share(
    screen: &Source,
    round: &Round,
    length: Duration,
    folder: &Path,
) -> std::io::Result<Taken> {
    let file = std::fs::File::create(folder.join(format!("{}.h264", round.file)))?;
    let mut file = BufWriter::new(file);
    let mut taken = Taken::default();
    let (tell, hear) = sync_channel(1024);
    let mut lost = 0_u64;
    let request = Request {
        source: screen.id,
        shape: round.shape,
        output: Output::Video,
        cursor: true,
        method: round.method,
        priority: round.priority,
    };
    let before = cpu();
    let start = Instant::now();
    let share = Share::start(request, move |event| {
        let event = match event {
            Event::Started(started) => Told::Started(started),
            Event::Encoded(encoded) => Told::Video(encoded),
            Event::Ended(problem) => Told::Ended(problem.to_string()),
            _ => return,
        };
        if tell.try_send((Instant::now(), event)).is_err() {
            lost += 1;
            tracing::warn!(lost, "the test program was too slow");
        }
    });
    let share = match share {
        Ok(share) => share,
        Err(e) => {
            taken.end = Some(e.to_string());
            return Ok(taken);
        }
    };
    let mut changes = round.changes.into_iter().enumerate();
    let mut next = changes.next();
    while start.elapsed() < length {
        if let Some((n, change)) = next
            && start.elapsed() * 3 > length * (u32::try_from(n).unwrap_or(0) + 1)
        {
            if let Some(shape) = change {
                share.set_shape(shape);
                share.keyframe();
            }
            next = changes.next();
        }
        taken.hung |= share.silent_for() > Duration::from_secs(2);
        match hear.recv_timeout(Duration::from_millis(100)) {
            Ok((came, Told::Video(encoded))) => {
                file.write_all(&encoded.bytes)?;
                taken.pictures.push(picture(came, &encoded));
            }
            Ok((_, Told::Started(started))) => taken.started.push(started),
            Ok((_, Told::Ended(problem))) => {
                taken.end = Some(problem);
                break;
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => {
                taken.end = Some("its thread is gone".into());
                break;
            }
        }
    }
    taken.over = Some(Instant::now());
    taken.length = start.elapsed();
    taken.cpu = cpu().zip(before).map(|(now, before)| now - before);
    taken.hung |= !share.stop(Duration::from_secs(3));
    file.flush()?;
    Ok(taken)
}

fn picture(came: Instant, encoded: &Encoded) -> Picture {
    Picture {
        came,
        after: came.saturating_duration_since(encoded.at),
        encoding: encoded.encoding,
        shown: encoded.at,
        bytes: encoded.bytes.len(),
        key: encoded.key,
        repeat: encoded.repeat,
        skipped: encoded.skipped,
        captured: encoded.captured,
    }
}

/// The value that `share` percent of the values stay below.
fn part<T: Copy + Ord>(values: &[T], share: usize) -> Option<T> {
    let mut sorted = values.to_vec();
    sorted.sort_unstable();
    let at = (sorted.len() * share / 100).min(sorted.len().checked_sub(1)?);
    sorted.get(at).copied()
}

fn times(values: &[Duration]) -> String {
    let at = |share| part(values, share).map_or(0.0, |v| v.as_secs_f64() * 1000.0);
    format!(
        "usually {:.1} ms, 95% below {:.1} ms, longest {:.1} ms",
        at(50),
        at(95),
        at(100)
    )
}

impl Taken {
    /// What the pictures of each whole second add up to, from the first one to
    /// the end of the round. A second without any is a 0.
    fn each_second(&self, mut worth: impl FnMut(&Picture) -> usize) -> Vec<usize> {
        let (Some(first), Some(over)) = (self.pictures.first(), self.over) else {
            return Vec::new();
        };
        let second = |at: Instant| {
            let second = at.saturating_duration_since(first.came).as_secs();
            usize::try_from(second).unwrap_or(0)
        };
        let mut seconds = vec![0; second(over)];
        for picture in &self.pictures {
            let worth = worth(picture);
            if let Some(sum) = seconds.get_mut(second(picture.came)) {
                *sum += worth;
            }
        }
        seconds
    }
}

fn summary(taken: &Taken) -> String {
    let length = taken.length.max(Duration::from_millis(1));
    let mut out = String::new();
    for s in &taken.started {
        let _ = writeln!(
            out,
            "  {} with {}{}, {}x{} sent as {}x{}, priority {}",
            s.card,
            s.encoder.as_deref().unwrap_or("no encoder"),
            if s.duplication {
                " (older capture)"
            } else {
                ""
            },
            s.source.width,
            s.source.height,
            s.size.width,
            s.size.height,
            if s.priority {
                "asked for"
            } else {
                "not asked for"
            },
        );
    }
    if taken.hung {
        out += "  IT HUNG\n";
    }
    if let Some(end) = &taken.end {
        let _ = writeln!(out, "  IT STOPPED: {end}");
    }
    if taken.pictures.is_empty() {
        out += "  no pictures\n";
        return out;
    }
    let fresh: Vec<_> = taken.pictures.iter().filter(|p| !p.repeat).collect();
    let seconds = taken.each_second(|p| usize::from(!p.repeat));
    let mut before = 0;
    let given = taken.each_second(|p| {
        let new = p.captured - before;
        before = p.captured;
        usize::try_from(new).unwrap_or(0)
    });
    let gaps: Vec<_> = fresh
        .windows(2)
        .filter_map(|two| Some(two.last()?.shown.duration_since(two.first()?.shown)))
        .collect();
    let after: Vec<_> = fresh.iter().map(|p| p.after).collect();
    let encoding: Vec<_> = taken.pictures.iter().map(|p| p.encoding).collect();
    let bytes: usize = taken.pictures.iter().map(|p| p.bytes).sum();
    let _ = writeln!(
        out,
        "  new pictures a second: usually {}, worst {}, each {seconds:?}",
        part(&seconds, 50).unwrap_or(0),
        part(&seconds, 0).unwrap_or(0),
    );
    let _ = writeln!(out, "  Windows gave each second: {given:?}");
    let _ = writeln!(out, "  between two pictures: {}", times(&gaps));
    let _ = writeln!(out, "  from screen to video: {}", times(&after));
    let _ = writeln!(out, "  of that, the encoder: {}", times(&encoding));
    let _ = writeln!(
        out,
        "  {} pictures, {} repeated, {} keyframes, {} left out, {:.1} Mbit a second",
        taken.pictures.len(),
        taken.pictures.len() - fresh.len(),
        taken.pictures.iter().filter(|p| p.key).count(),
        taken.pictures.last().map_or(0, |p| p.skipped),
        bytes as f64 * 8.0 / 1_000_000.0 / length.as_secs_f64(),
    );
    let rate = taken.each_second(|p| p.bytes * 8);
    let rate: Vec<_> = rate.iter().map(|r| r / 100_000).collect();
    let _ = writeln!(out, "  each second, in tenths of a Mbit: {rate:?}");
    let cores = std::thread::available_parallelism().map_or(1, usize::from);
    if let Some(cpu) = taken.cpu {
        let whole = cpu.as_secs_f64() / length.as_secs_f64() * 100.0;
        let _ = writeln!(
            out,
            "  processor: {whole:.1}% of one core, {:.2}% of all {cores}",
            whole / cores as f64
        );
    }
    out
}

/// The time this program used the processor.
#[cfg(windows)]
fn cpu() -> Option<Duration> {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
    let none = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    let (mut start, mut end, mut kernel, mut user) = (none, none, none, none);
    // SAFETY: the value stands for this process.
    let own = unsafe { GetCurrentProcess() };
    // SAFETY: the four pointers are valid for the call.
    let known = unsafe {
        GetProcessTimes(
            own,
            &raw mut start,
            &raw mut end,
            &raw mut kernel,
            &raw mut user,
        )
    };
    let time = |t: FILETIME| {
        let steps = (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime);
        Duration::from_nanos(steps * 100)
    };
    (known != 0).then(|| time(kernel) + time(user))
}

#[cfg(not(windows))]
fn cpu() -> Option<Duration> {
    None
}
