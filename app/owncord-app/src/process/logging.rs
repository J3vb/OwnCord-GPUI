//! Tracing initialisation (D-20, LOG-5).
//!
//! One facade: `tracing`. Records from the `log` crate (LiveKit and libwebrtc
//! use it) are bridged into `tracing` with their target unchanged, and those
//! media targets are capped at `warn` because their debug output can carry
//! signal URLs with access tokens. The cap is a separate filter that the
//! `OWNCORD_LOG` directive cannot override; only `OWNCORD_LOG_MEDIA=1` on a
//! development build lifts it.
//!
//! Lines go to the rolling log file (DIAG-5), to the newest lines kept for
//! Settings > Diagnostics & logs, and to a terminal when one shows the error
//! output. The file and the terminal sit behind a non-blocking, lossy writer
//! so a slow one never blocks a caller. The least serious level taken
//! follows `logs.min_level`, unless `OWNCORD_LOG` is set. A media line that
//! comes again and again is written once a minute.

use std::fmt::{self as text, Debug, Write as _};
use std::io::{self, IsTerminal as _};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use gpui::{App, Task};
use owncord_client::logs::{
    CLIENT_LOG, LOG_FILE_BYTES, LOG_FILES, LogLevel, LogLine, LogRing, RollingLog, one_line,
    part_of,
};
use owncord_client::platform::ErrorFile;
use owncord_client::settings::registry;
use owncord_client::{SettingGroup, SettingsStore};
use owncord_services::follow_settings;
use tracing::field::{Field, Visit};
use tracing::level_filters::LevelFilter;
use tracing_appender::non_blocking::{NonBlocking, NonBlockingBuilder, WorkerGuard};
use tracing_log::NormalizeEvent as _;
use tracing_subscriber::filter::{EnvFilter, Targets};
use tracing_subscriber::fmt::format::Writer;
use tracing_subscriber::fmt::time::{FormatTime as _, SystemTime as Now};
use tracing_subscriber::fmt::{FmtContext, FormatEvent, MakeWriter};
use tracing_subscriber::layer::{Context, Filter, Layer, SubscriberExt};
use tracing_subscriber::registry::LookupSpan;
use tracing_subscriber::reload;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::{Registry, fmt};

use self::repeats::Repeats;

mod repeats;

/// Environment variable with the `tracing` filter directive.
pub const LOG_ENV: &str = "OWNCORD_LOG";
/// Environment variable that lifts the media cap on development builds.
pub const LOG_MEDIA_ENV: &str = "OWNCORD_LOG_MEDIA";
/// How long the end of the app waits for the writer threads.
pub const FLUSH: Duration = Duration::from_millis(200);
/// Directive used when `OWNCORD_LOG` is unset or empty (release level).
pub const DEFAULT_DIRECTIVE: &str = "info";

/// Target prefixes of the LiveKit SDK and libwebrtc. A prefix matches every
/// target that starts with it (`livekit` covers `livekit_api`,
/// `livekit_net`, ...).
pub const MEDIA_TARGETS: &[&str] = &["livekit", "libwebrtc", "webrtc_sys"];

/// Target prefixes of the network libraries under `owncord-transport`. Their
/// trace output prints whole requests, and a LiveKit signalling request
/// carries its access token, so they are capped at [`MEDIA_CAP`] always,
/// even when the media cap is lifted.
pub const NETWORK_TARGETS: &[&str] = &[
    "tungstenite",
    "tokio_tungstenite",
    "hyper",
    "reqwest",
    "rustls",
    "h2",
];

/// Ceiling for [`MEDIA_TARGETS`] unless lifted.
pub const MEDIA_CAP: LevelFilter = LevelFilter::WARN;

/// What the logging set-up reads from the environment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogSettings {
    /// `tracing-subscriber` filter directive, for example `info,owncord_core=debug`.
    pub directive: String,
    /// Whether the media cap is lifted.
    pub media_uncapped: bool,
    /// Whether [`LOG_ENV`] gave the directive; the setting does not change
    /// it then.
    pub from_env: bool,
}

impl Default for LogSettings {
    fn default() -> Self {
        Self {
            directive: DEFAULT_DIRECTIVE.to_owned(),
            media_uncapped: false,
            from_env: false,
        }
    }
}

impl LogSettings {
    /// Reads [`LOG_ENV`] and [`LOG_MEDIA_ENV`].
    pub fn from_env() -> Self {
        Self::from_values(
            std::env::var(LOG_ENV).ok(),
            std::env::var(LOG_MEDIA_ENV).ok(),
            cfg!(debug_assertions),
        )
    }

    /// Builds settings from raw values; `dev_build` gates the media override.
    pub fn from_values(log: Option<String>, log_media: Option<String>, dev_build: bool) -> Self {
        let directive = log
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty());
        let media_uncapped = dev_build && log_media.as_deref().map(str::trim) == Some("1");
        Self {
            from_env: directive.is_some(),
            directive: directive.unwrap_or_else(|| DEFAULT_DIRECTIVE.to_owned()),
            media_uncapped,
        }
    }
}

/// Why logging could not be initialised.
#[derive(Debug)]
pub enum LogInitError {
    /// The directive did not parse; the message names the problem.
    BadDirective(String),
    /// A global subscriber was already installed.
    AlreadyInitialised(String),
}

impl text::Display for LogInitError {
    fn fmt(&self, f: &mut text::Formatter<'_>) -> text::Result {
        match self {
            Self::BadDirective(reason) => write!(f, "invalid {LOG_ENV} directive: {reason}"),
            Self::AlreadyInitialised(reason) => write!(f, "logging already initialised: {reason}"),
        }
    }
}

impl std::error::Error for LogInitError {}

/// The media cap as a filter: everything passes except [`NETWORK_TARGETS`]
/// and (unless lifted) [`MEDIA_TARGETS`] above [`MEDIA_CAP`].
pub fn media_cap(uncapped: bool) -> Targets {
    let all = NETWORK_TARGETS.iter().fold(
        Targets::new().with_default(LevelFilter::TRACE),
        |targets, target| targets.with_target(*target, MEDIA_CAP),
    );
    if uncapped {
        return all;
    }
    MEDIA_TARGETS.iter().fold(all, |targets, target| {
        targets.with_target(*target, MEDIA_CAP)
    })
}

/// The combined filter: the user's directive AND the media cap.
pub fn filter<S>(settings: &LogSettings) -> Result<impl Filter<S> + use<S>, LogInitError>
where
    S: tracing::Subscriber + for<'a> LookupSpan<'a>,
{
    Ok(tracing_subscriber::filter::FilterExt::and(
        env_filter(&settings.directive)?,
        media_cap(settings.media_uncapped),
    ))
}

fn env_filter(directive: &str) -> Result<EnvFilter, LogInitError> {
    EnvFilter::builder()
        .with_default_directive(LevelFilter::INFO.into())
        .parse(directive)
        .map_err(|err| LogInitError::BadDirective(err.to_string()))
}

/// A formatting layer writing to `writer` behind [`filter`].
pub fn layer<S, W>(settings: &LogSettings, writer: W) -> Result<impl Layer<S>, LogInitError>
where
    S: tracing::Subscriber + for<'a> LookupSpan<'a>,
    W: for<'w> MakeWriter<'w> + Send + Sync + 'static,
{
    let filter = filter::<S>(settings)?;
    Ok(lines_to(writer).with_filter(filter))
}

/// The directive for the setting's `level`: details come from this app only,
/// not from every library in it.
const fn directive_for(level: LogLevel) -> &'static str {
    match level {
        LogLevel::Debug => "info,owncord=debug,feat_=debug",
        LogLevel::Info => DEFAULT_DIRECTIVE,
        LogLevel::Warn => "warn",
        LogLevel::Error => "error",
    }
}

/// Writes each event as one line to `writer`.
fn lines_to<S, W>(writer: W) -> impl Layer<S>
where
    S: tracing::Subscriber + for<'a> LookupSpan<'a>,
    W: for<'w> MakeWriter<'w> + Send + Sync + 'static,
{
    fmt::layer()
        .with_ansi(false)
        .with_writer(writer)
        .event_format(Lines::default())
}

/// The format of the file and the terminal: the time, the level, where it
/// is from and the text, always on one line (LOG-4).
#[derive(Default)]
struct Lines(Repeats);

impl<S, N> FormatEvent<S, N> for Lines
where
    S: tracing::Subscriber + for<'a> LookupSpan<'a>,
    N: for<'a> fmt::FormatFields<'a> + 'static,
{
    fn format_event(
        &self,
        _: &FmtContext<'_, S, N>,
        mut out: Writer<'_>,
        event: &tracing::Event<'_>,
    ) -> text::Result {
        let bridged = event.normalized_metadata();
        let meta = bridged.as_ref().unwrap_or_else(|| event.metadata());
        let Some(line) = self.0.line(meta, LineText::of(event), Instant::now()) else {
            return Ok(());
        };
        Now.format_time(&mut out)?;
        let (level, target) = (meta.level(), meta.target());
        writeln!(out, " {level:>5} {target}: {line}")
    }
}

/// Keeps each line for the settings page.
struct Kept {
    lines: Arc<LogRing>,
    repeats: Repeats,
}

impl Kept {
    fn new(lines: &Arc<LogRing>) -> Self {
        Self {
            lines: Arc::clone(lines),
            repeats: Repeats::default(),
        }
    }
}

/// Writes an event as `message name=value ...`.
#[derive(Default)]
struct LineText {
    message: String,
    values: String,
}

impl LineText {
    fn of(event: &tracing::Event<'_>) -> String {
        let mut text = Self::default();
        event.record(&mut text);
        one_line(&format!("{}{}", text.message, text.values))
    }
}

impl Visit for LineText {
    fn record_debug(&mut self, field: &Field, value: &dyn Debug) {
        // A String takes every write.
        let _ = match field.name() {
            "message" => write!(self.message, "{value:?}"),
            // What the `log` bridge adds about the source line.
            name if name.starts_with("log.") => Ok(()),
            name => write!(self.values, " {name}={value:?}"),
        };
    }
}

impl<S: tracing::Subscriber> Layer<S> for Kept {
    fn on_event(&self, event: &tracing::Event<'_>, _: Context<'_, S>) {
        let bridged = event.normalized_metadata();
        let meta = bridged.as_ref().unwrap_or_else(|| event.metadata());
        let line = (self.repeats).line(meta, LineText::of(event), Instant::now());
        let Some(line) = line else {
            return;
        };
        let at = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        self.lines.push(LogLine {
            at_ms: i64::try_from(at.as_millis()).unwrap_or(i64::MAX),
            level: match *meta.level() {
                tracing::Level::ERROR => LogLevel::Error,
                tracing::Level::WARN => LogLevel::Warn,
                tracing::Level::INFO => LogLevel::Info,
                _ => LogLevel::Debug,
            },
            part: part_of(meta.target()).into(),
            text: line.into(),
        });
    }
}

/// The size the file with other libraries' error output is closed at.
const ERRORS_MAX: u64 = 1024 * 1024;

/// How many lines may wait for the disk; more are dropped. The queue takes
/// the memory for all of them when it is made (32 bytes each).
const LINES_WAITING: usize = 4096;

/// What libraries write to the error output: this run's in `libraries.log`,
/// the last one's in `libraries.1.log`.
#[must_use]
pub fn library_errors(dir: &Path) -> ErrorFile {
    ErrorFile {
        path: dir.join("libraries.log"),
        older: dir.join("libraries.1.log"),
        max: ERRORS_MAX,
    }
}

/// The installed log, as the app and its settings page use it.
#[derive(Clone, Default)]
pub struct Logs {
    /// The newest lines.
    pub kept: Arc<LogRing>,
    /// The log folder.
    pub dir: Option<PathBuf>,
    /// Whether the log file in it is written.
    pub written: bool,
    /// The file other libraries' error output goes to.
    pub errors: Option<ErrorFile>,
    level: Option<reload::Handle<EnvFilter, Registry>>,
    file: Option<SharedLog>,
}

/// The log file: its writer thread adds to it, a clear empties it.
#[derive(Clone)]
struct SharedLog(Arc<Mutex<RollingLog>>);

impl io::Write for SharedLog {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .flush()
    }
}

impl Logs {
    /// Deletes the log files and the lines kept for the settings page; the
    /// log goes on. Returns whether every file went. Blocks on the disk.
    #[must_use]
    pub fn clear(&self) -> bool {
        let file = self
            .file
            .as_ref()
            .map(|SharedLog(file)| file.lock().unwrap_or_else(PoisonError::into_inner).clear());
        // Also when this run writes none: an earlier one may have.
        let errors = self.dir.as_deref().map(|d| library_errors(d).clear());
        self.kept.clear();
        let mut all = true;
        // Logged with the file's lock free: its writer takes it.
        for e in [file, errors].into_iter().flatten().filter_map(Result::err) {
            tracing::warn!(error = %e, "a log file could not be deleted");
            all = false;
        }
        all
    }

    /// Takes `level` and what is more serious from now on. Without effect
    /// while [`LOG_ENV`] decides.
    pub fn set_level(&self, level: LogLevel) {
        let Some(handle) = &self.level else {
            return;
        };
        let done = env_filter(directive_for(level))
            .map(|f| handle.reload(f))
            .is_ok_and(|r| r.is_ok());
        if done {
            log::set_max_level(match level {
                LogLevel::Debug | LogLevel::Info => log::LevelFilter::Info,
                LogLevel::Warn => log::LevelFilter::Warn,
                LogLevel::Error => log::LevelFilter::Error,
            });
        }
    }
}

/// Follows `logs.min_level` in `store` while the returned task lives.
pub fn follow(logs: Logs, store: &SettingsStore, cx: &mut App) -> Task<()> {
    let mut last = None;
    follow_settings(store, SettingGroup::Logs, cx, move |values, _| {
        let level = LogLevel::from_setting(values.text(registry::LOG_MIN_LEVEL));
        if let Some(level) = level.filter(|_| level != last) {
            logs.set_level(level);
        }
        last = level;
    })
}

/// Installs the global subscriber and the `log` bridge, writing into `dir`
/// (created when missing), the kept lines and a terminal. Keep the guards
/// alive until exit: they flush on drop.
///
/// # Errors
///
/// [`LogInitError`]. A log file that cannot be opened is not one: the rest
/// goes on, and says so.
pub fn init(
    settings: &LogSettings,
    dir: Option<&Path>,
) -> Result<(Logs, Vec<WorkerGuard>), LogInitError> {
    let (env, level) = reload::Layer::new(env_filter(&settings.directive)?);
    let filter =
        tracing_subscriber::filter::FilterExt::and(env, media_cap(settings.media_uncapped));
    let kept = Arc::new(LogRing::default());
    let opened = dir.map(|d| RollingLog::open(d, CLIENT_LOG, LOG_FILES, LOG_FILE_BYTES));
    let (file, not_kept) = match opened.transpose() {
        Ok(file) => (file, None),
        Err(e) => (None, Some(e)),
    };
    let file = file.map(|f| SharedLog(Arc::new(Mutex::new(f))));
    let written = file.is_some();
    let shared = file.clone();
    let mut guards = Vec::new();
    let mut behind = |(writer, guard): (NonBlocking, WorkerGuard)| {
        guards.push(guard);
        lines_to(writer)
    };
    let builder = |name| {
        let builder = NonBlockingBuilder::default().lossy(true);
        (builder.buffered_lines_limit(LINES_WAITING)).thread_name(name)
    };
    let file = file.map(|f| behind(builder("oc-log").finish(f)));
    let terminal = io::stderr()
        .is_terminal()
        .then(|| behind(builder("oc-log-term").finish(io::stderr())));
    let sinks = Kept::new(&kept).and_then(file).and_then(terminal);
    tracing_subscriber::registry()
        .with(sinks.with_filter(filter))
        .try_init()
        .map_err(|err| LogInitError::AlreadyInitialised(err.to_string()))?;
    if let Some(e) = not_kept {
        tracing::warn!(error = %e, "the log is not kept on disk");
    }
    let logs = Logs {
        kept,
        dir: dir.map(Path::to_path_buf),
        written,
        errors: None,
        level: (!settings.from_env).then_some(level),
        file: shared,
    };
    Ok((logs, guards))
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use tracing::Level;
    use tracing_subscriber::layer::SubscriberExt;

    use super::*;

    #[derive(Clone, Default)]
    struct Capture(Arc<Mutex<Vec<u8>>>);

    impl io::Write for Capture {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    impl<'w> MakeWriter<'w> for Capture {
        type Writer = Capture;
        fn make_writer(&'w self) -> Self::Writer {
            self.clone()
        }
    }

    impl Capture {
        fn text(&self) -> String {
            String::from_utf8(self.0.lock().unwrap().clone()).unwrap()
        }
    }

    /// The logger of the process, passing every level on. It and its level
    /// are one for all tests, so those that use them run one at a time.
    fn process_log() -> std::sync::MutexGuard<'static, ()> {
        static ALONE: Mutex<()> = Mutex::new(());
        let alone = ALONE.lock().unwrap_or_else(PoisonError::into_inner);
        let _ = tracing_log::LogTracer::init();
        log::set_max_level(log::LevelFilter::Trace);
        alone
    }

    fn run(settings: &LogSettings, emit: impl FnOnce()) -> String {
        let capture = Capture::default();
        let layer = layer::<Registry, _>(settings, capture.clone()).unwrap();
        let subscriber = tracing_subscriber::registry().with(layer);
        tracing::subscriber::with_default(subscriber, emit);
        capture.text()
    }

    #[test]
    fn media_targets_are_capped_at_warn() {
        let cap = media_cap(false);
        for target in [
            "livekit",
            "livekit_api::signal",
            "livekit_net",
            "libwebrtc::native",
            "webrtc_sys",
        ] {
            assert!(
                !cap.would_enable(target, &Level::INFO),
                "{target} info must be dropped"
            );
            assert!(
                cap.would_enable(target, &Level::WARN),
                "{target} warn must pass"
            );
        }
        assert!(cap.would_enable("owncord_core::session", &Level::TRACE));
    }

    // Edge case: a user directive asking for media debug output must not lift
    // the cap; only the development-build override does.
    #[test]
    fn user_directive_cannot_raise_media_targets() {
        let settings = LogSettings::from_values(Some("trace,livekit=trace".into()), None, true);
        let out = run(&settings, || {
            tracing::debug!(target: "livekit::signal_client", "signal url secret-marker");
            tracing::warn!(target: "livekit::signal_client", "media warning");
            tracing::debug!(target: "owncord_core", "core debug");
        });
        assert!(!out.contains("secret-marker"), "{out}");
        assert!(out.contains("media warning"), "{out}");
        assert!(out.contains("core debug"), "{out}");
    }

    // The path LiveKit and libwebrtc actually use: `log` records reach
    // tracing through the tracing-log bridge with their target unchanged,
    // and the media cap applies to them too.
    #[test]
    fn log_records_from_media_targets_are_capped() {
        let _alone = process_log();
        let settings = LogSettings::from_values(Some("trace".into()), None, true);
        let out = run(&settings, || {
            log::debug!(target: "livekit::x", "signal url log-secret-marker");
            log::info!(target: "webrtc_sys::y", "media info log-info-marker");
            log::warn!(target: "livekit::x", "media warning via log");
        });
        assert!(!out.contains("log-secret-marker"), "{out}");
        assert!(!out.contains("log-info-marker"), "{out}");
        assert!(
            out.contains("media warning via log"),
            "bridge must deliver: {out}"
        );
    }

    #[test]
    fn network_library_logs_stay_capped_when_media_is_lifted() {
        let _alone = process_log();
        let settings = LogSettings::from_values(Some("trace".into()), Some("1".into()), true);
        assert!(settings.media_uncapped);
        let out = run(&settings, || {
            log::trace!(target: "tungstenite::handshake::client", "Request: /rtc?access_token=log-token-marker");
            log::debug!(target: "hyper_util::client", "request log-hyper-marker");
            log::debug!(target: "livekit::x", "lifted media log-media-marker");
            log::warn!(target: "tungstenite::protocol", "network warning via log");
        });
        assert!(!out.contains("log-token-marker"), "{out}");
        assert!(!out.contains("log-hyper-marker"), "{out}");
        assert!(
            out.contains("log-media-marker"),
            "media cap must lift: {out}"
        );
        assert!(out.contains("network warning via log"), "{out}");
    }

    #[test]
    fn media_override_only_on_development_builds() {
        let release = LogSettings::from_values(None, Some("1".into()), false);
        assert!(!release.media_uncapped);
        let dev = LogSettings::from_values(None, Some("1".into()), true);
        assert!(dev.media_uncapped);
        let out = run(
            &LogSettings {
                directive: "debug".into(),
                ..dev
            },
            || {
                tracing::debug!(target: "libwebrtc", "media debug");
            },
        );
        assert!(out.contains("media debug"), "{out}");
    }

    /// As without IPv6 every two seconds, or for each frame that cannot be
    /// decrypted.
    #[test]
    fn a_media_line_that_comes_again_and_again_leaves_room_for_the_rest() {
        let kept = Arc::new(LogRing::default());
        let file = Capture::default();
        let subscriber =
            tracing_subscriber::registry().with(Kept::new(&kept).and_then(lines_to(file.clone())));
        tracing::subscriber::with_default(subscriber, || {
            tracing::info!(target: "owncord_core", "ours");
            for n in 0..10_000 {
                tracing::warn!(target: "libwebrtc", "Socket creation failed: Address family not supported");
                if n == 5_000 {
                    tracing::warn!(target: "libwebrtc", "another line");
                    tracing::warn!(target: "owncord_core", "ours");
                }
            }
        });
        let expected = [
            "ours",
            "Socket creation failed: Address family not supported",
            "another line",
            "ours",
        ];
        let kept = kept.lines();
        assert_eq!(kept.iter().map(|l| &*l.text).collect::<Vec<_>>(), expected);
        let file = file.text();
        let written = file.lines().map(|l| l.split_once(": ").unwrap().1);
        assert_eq!(written.collect::<Vec<_>>(), expected);
    }

    // Edge case: an unset, empty or invalid directive never panics; empty
    // falls back to the default, invalid is reported for the caller to fall
    // back.
    #[test]
    fn directive_defaults_and_errors() {
        assert_eq!(
            LogSettings::from_values(None, None, false),
            LogSettings::default()
        );
        assert_eq!(
            LogSettings::from_values(Some("  ".into()), None, false).directive,
            DEFAULT_DIRECTIVE
        );
        let bad = LogSettings {
            directive: "owncord_core=notalevel".into(),
            ..LogSettings::default()
        };
        assert!(matches!(
            layer::<Registry, _>(&bad, Capture::default()),
            Err(LogInitError::BadDirective(_))
        ));
        let out = run(&LogSettings::default(), || {
            tracing::debug!("hidden");
            tracing::info!("shown");
        });
        assert!(!out.contains("hidden") && out.contains("shown"), "{out}");
    }

    // What the settings page shows: our own details only at Debug, other
    // libraries' never, and a peer's text on one line.
    #[test]
    fn the_kept_lines_follow_the_level_and_name_their_part() {
        let _alone = process_log();
        let kept = Arc::new(LogRing::default());
        let (env, level) = reload::Layer::new(env_filter(DEFAULT_DIRECTIVE).unwrap());
        let filter = tracing_subscriber::filter::FilterExt::and(env, media_cap(false));
        let logs = Logs {
            kept: Arc::clone(&kept),
            dir: None,
            written: false,
            errors: None,
            level: Some(level),
            file: None,
        };
        let subscriber = tracing_subscriber::registry().with(Kept::new(&kept).with_filter(filter));
        let emit = || {
            tracing::debug!(target: "owncord_client::images::store", "ours");
            tracing::debug!(target: "naga", "theirs");
            tracing::debug!(target: "livekit::signal", "media");
            tracing::warn!(target: "feat_chat::views", host = %"a\nb", "odd reply");
        };
        let texts = || -> Vec<String> {
            let lines = kept.lines();
            kept.clear();
            (lines.iter())
                .map(|l| format!("{} [{}] {}", l.level.word(), l.part, l.text))
                .collect()
        };
        tracing::subscriber::with_default(subscriber, || {
            emit();
            assert_eq!(texts(), ["WARN [views] odd reply host=a b"]);
            logs.set_level(LogLevel::Debug);
            emit();
            assert_eq!(
                texts(),
                ["DEBUG [images] ours", "WARN [views] odd reply host=a b"]
            );
            logs.set_level(LogLevel::Error);
            emit();
            assert!(texts().is_empty());
        });
    }

    #[expect(
        clippy::disallowed_methods,
        reason = "the test looks at the files the clear left"
    )]
    #[test]
    fn a_clear_empties_the_files_and_the_log_goes_on() {
        use std::io::Write as _;

        let dir = std::env::temp_dir().join(format!("oc-clear-logs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let log = RollingLog::open(&dir, "app", 2, 1_000).unwrap();
        let mut file = SharedLog(Arc::new(Mutex::new(log)));
        let errors = library_errors(&dir);
        std::fs::write(&errors.path, "now").unwrap();
        std::fs::write(&errors.older, "before").unwrap();
        file.write_all(b"old\n").unwrap();
        let logs = Logs {
            file: Some(file.clone()),
            dir: Some(dir.clone()),
            ..Logs::default()
        };
        assert!(logs.clear());
        file.write_all(b"new\n").unwrap();
        let text = |p: &Path| std::fs::read_to_string(p).unwrap();
        assert_eq!(text(&dir.join("app.log")), "new\n");
        assert_eq!(text(&errors.path), "");
        assert!(!errors.older.exists());
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(errors.clear().is_ok(), "nothing there is fine");
    }

    #[test]
    fn the_environment_decides_over_the_setting() {
        let set = LogSettings::from_values(Some("debug".into()), None, false);
        assert!(set.from_env);
        assert!(!LogSettings::from_values(Some(" ".into()), None, false).from_env);
    }
}
