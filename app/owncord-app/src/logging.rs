//! Tracing initialisation (D-20, LOG-5).
//!
//! One facade: `tracing`. Records from the `log` crate (LiveKit and libwebrtc
//! use it) are bridged into `tracing` with their target unchanged, and those
//! media targets are capped at `warn` because their debug output can carry
//! signal URLs with access tokens. The cap is a separate filter that the
//! `OWNCORD_LOG` directive cannot override; only `OWNCORD_LOG_MEDIA=1` on a
//! development build lifts it.
//!
//! Output goes through a non-blocking, lossy writer so a slow sink never
//! blocks a caller. File output with rotation arrives with `owncord-persist`.

use std::io;

use tracing::level_filters::LevelFilter;
use tracing_appender::non_blocking::{NonBlockingBuilder, WorkerGuard};
use tracing_subscriber::filter::{EnvFilter, Targets};
use tracing_subscriber::fmt::MakeWriter;
use tracing_subscriber::layer::{Filter, Layer, SubscriberExt};
use tracing_subscriber::registry::LookupSpan;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::{Registry, fmt};

/// Environment variable with the `tracing` filter directive.
pub const LOG_ENV: &str = "OWNCORD_LOG";
/// Environment variable that lifts the media cap on development builds.
pub const LOG_MEDIA_ENV: &str = "OWNCORD_LOG_MEDIA";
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
}

impl Default for LogSettings {
    fn default() -> Self {
        Self {
            directive: DEFAULT_DIRECTIVE.to_owned(),
            media_uncapped: false,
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
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| DEFAULT_DIRECTIVE.to_owned());
        let media_uncapped = dev_build && log_media.as_deref().map(str::trim) == Some("1");
        Self {
            directive,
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

impl std::fmt::Display for LogInitError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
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
    let env = EnvFilter::builder()
        .with_default_directive(LevelFilter::INFO.into())
        .parse(&settings.directive)
        .map_err(|err| LogInitError::BadDirective(err.to_string()))?;
    Ok(tracing_subscriber::filter::FilterExt::and(
        env,
        media_cap(settings.media_uncapped),
    ))
}

/// A formatting layer writing to `writer` behind [`filter`].
pub fn layer<S, W>(settings: &LogSettings, writer: W) -> Result<impl Layer<S>, LogInitError>
where
    S: tracing::Subscriber + for<'a> LookupSpan<'a>,
    W: for<'w> MakeWriter<'w> + Send + Sync + 'static,
{
    let filter = filter::<S>(settings)?;
    Ok(fmt::layer()
        .with_ansi(false)
        .with_writer(writer)
        .with_filter(filter))
}

/// Installs the global subscriber and the `log` bridge, writing to stderr
/// through a lossy non-blocking writer. Keep the guard alive until exit: it
/// flushes on drop.
pub fn init(settings: &LogSettings) -> Result<WorkerGuard, LogInitError> {
    let (writer, guard) = NonBlockingBuilder::default()
        .lossy(true)
        .thread_name("oc-log")
        .finish(io::stderr());
    let layer = layer::<Registry, _>(settings, writer)?;
    tracing_subscriber::registry()
        .with(layer)
        .try_init()
        .map_err(|err| LogInitError::AlreadyInitialised(err.to_string()))?;
    Ok(guard)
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
        static BRIDGE: std::sync::Once = std::sync::Once::new();
        BRIDGE.call_once(|| {
            // Another test binary thread may have installed a logger first;
            // either way the bridge below is the process logger.
            let _ = tracing_log::LogTracer::init();
        });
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
        static BRIDGE: std::sync::Once = std::sync::Once::new();
        BRIDGE.call_once(|| {
            let _ = tracing_log::LogTracer::init();
        });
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
            media_uncapped: false,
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
}
