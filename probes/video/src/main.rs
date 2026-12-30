//! Which ways can this computer read a video of a message, and what do they cost?
//!
//! `video-probe <way> <file> [threads]` decodes the whole file once and prints
//! one line. One run per process, so the memory is that way's own.
//! `video-probe list` names the picture decoders of Windows.

mod rust;

#[cfg(target_os = "linux")]
mod gst;
#[cfg(windows)]
mod mf;
mod usage;

use std::time::Instant;

/// What a way reports while it decodes.
pub struct Report {
    started: Instant,
    pub codec: String,
    pub width: u32,
    pub height: u32,
    pub seconds: f64,
    pub opened_ms: f64,
    pub first_ms: f64,
    pub frames: u64,
    pub sound: String,
    /// The checksum of every picture's I420, when `HASH=1`.
    hash: Option<Vec<String>>,
}

impl Report {
    fn new() -> Self {
        Self {
            started: Instant::now(),
            codec: String::new(),
            width: 0,
            height: 0,
            seconds: 0.0,
            opened_ms: 0.0,
            first_ms: 0.0,
            frames: 0,
            sound: String::from("-"),
            hash: std::env::var_os("HASH").map(|_| Vec::new()),
        }
    }

    pub fn opened(&mut self) {
        self.opened_ms = self.started.elapsed().as_secs_f64() * 1e3;
    }

    /// One picture, in the order it is shown.
    pub fn picture<'a>(&mut self, rows: impl FnOnce() -> Vec<&'a [u8]>) {
        if self.frames == 0 {
            self.first_ms = self.started.elapsed().as_secs_f64() * 1e3;
        }
        self.frames += 1;
        if let Some(hash) = &mut self.hash {
            let mut one = md5::Context::new();
            rows().iter().for_each(|row| one.consume(row));
            hash.push(format!("{:x}", one.finalize()));
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    #[cfg(windows)]
    if args.first().is_some_and(|way| way == "list") {
        if let Err(error) = mf::list() {
            eprintln!("{error:#}");
        }
        return;
    }
    let (Some(way), Some(file)) = (args.first(), args.get(1)) else {
        eprintln!("video-probe <rust|rusty|gst|mf> <file> [threads]");
        std::process::exit(2);
    };
    let threads = args.get(2).and_then(|n| n.parse().ok()).unwrap_or(1);
    let mut report = Report::new();
    let result = match way.as_str() {
        "rust" => rust::run(file, threads, false, &mut report),
        "rusty" => rust::run(file, threads, true, &mut report),
        #[cfg(target_os = "linux")]
        "gst" => gst::run(file, threads, &mut report),
        #[cfg(windows)]
        "mf" => mf::run(file, &mut report),
        _ => Err(anyhow::anyhow!("no such way here")),
    };
    let wall = report.started.elapsed().as_secs_f64();
    let (cpu, peak) = usage::now();
    let name = std::path::Path::new(file)
        .file_name()
        .unwrap_or_default()
        .to_string_lossy();
    let each = |total: f64| total * 1e3 / report.frames.max(1) as f64;
    if let Some(hash) = &report.hash {
        println!("{}", hash.join("\n"));
        return;
    }
    println!(
        "{way:<6}{name:<26}{:<6}{:>5}x{:<5}{:>6.2}s open {:>6.1}ms first {:>6.1}ms {:>4} pictures {:>6.2}ms each {:>6.2}ms cpu peak {:>4}MB sound {} {}",
        report.codec,
        report.width,
        report.height,
        report.seconds,
        report.opened_ms,
        report.first_ms,
        report.frames,
        each(wall),
        each(cpu),
        peak / 1_000_000,
        report.sound,
        match result {
            Ok(()) => "ok".into(),
            Err(error) => format!("FAILED: {error:#}"),
        },
    );
}
