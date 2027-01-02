//! The interop peer: the real client stack in one process, driven over
//! stdin and reporting on stdout (one JSON object per line).
//!
//! ```text
//! interop-peer --server http://127.0.0.1:PORT --user alice --channel voice-one
//!              --tone-hz 440 --expect-hz 660 [--pin SHA256-HEX]
//!              [--makes-video]
//! ```
//!
//! The password comes from `OWNCORD_INTEROP_PASSWORD`. Commands on stdin:
//! `join`, `leave`, `watch USER` (that user's camera, drawn as a tile of
//! 320x180), `unwatch`, `camera on` and `camera off` (one that shows red and
//! blue in turn), `format NAME` (a value of `voice.video_format`), `music on`
//! and `music off` (a tone on the left, another on the right), `listen USER`
//! and `unlisten` (that user's music), `hear-screen USER` and `unhear-screen`
//! (the sound of their shared screen), `share sharp`, `share smooth`,
//! `share copied` (with a smaller copy beside it) and `share off` (a screen of
//! two colours in turn), `report`, `quit`. With `--makes-video` a graphics card
//! stands in that encodes the screen itself. A plain `http` server must be on
//! this machine (NET-2); an `https` server needs
//! `--pin`, the leaf certificate's SHA-256, and is trusted only when the certificate
//! it presents has exactly that fingerprint (the trust-on-first-use flow of
//! a real sign-in, with the answer given up front).
//!
//! `harness/interop.spec.ts` is the only caller.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: the whole crate is test support"
)]
#![allow(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::main] expands to Runtime::block_on; a test program"
)]

use std::process::ExitCode;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use owncord_client::settings::{SettingValue, registry};
use owncord_client::{
    AccountData, Client, ClientError, ClientHandle, ClientTimings, ConnectParams, PeerPinStore,
    ServerMap, SignInApi, SignInStep, sign_in,
};
use owncord_core::ConnectionState;
use owncord_interop_tests::audio::SyntheticAudio;
use owncord_interop_tests::observe::{Observed, observe};
use owncord_interop_tests::pictures::Watched;
use owncord_interop_tests::screens::ColourScreen;
use owncord_interop_tests::servers::{EngineServers, MemoryBackend};
use owncord_interop_tests::sounds::ToneApp;
use owncord_platform::Keychain;
use owncord_proto::{ChannelId, SessionId, UserId};
use owncord_transport::{
    AddrPolicy, LiveKitClients, PinStore, ServerAddr, Transport, TransportError, TransportOptions,
    register_livekit_clients,
};
use owncord_voice::camera::fake::FakeCameras;
use owncord_voice::screen::Output;
use owncord_voice::{Devices, LiveKitEngine};
use owncord_voice_api::{
    CallOwnership, InfoWatch, ScreenShare, ScreenSource, ShareMode, ShareQuality, SharedSound,
    SoundTarget, VideoKind, VideoSource, VideoViews,
};
use secrecy::{ExposeSecret, SecretString};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::time::Instant;

/// Prints one event line.
fn emit(event: &str, fields: Value) {
    let mut line = json!({ "event": event });
    if let (Some(obj), Some(more)) = (line.as_object_mut(), fields.as_object()) {
        obj.extend(more.clone());
    }
    println!("{line}");
}

struct Args {
    server: String,
    user: String,
    channel: String,
    tone_hz: u32,
    expect_hz: f64,
    pin: Option<String>,
    makes_video: bool,
}

fn parse_args() -> Result<Args, String> {
    let mut args = std::env::args().skip(1);
    let (mut server, mut user, mut channel) = (None, None, None);
    let (mut tone_hz, mut expect_hz, mut pin) = (440_u32, 660.0_f64, None);
    let mut makes_video = false;
    while let Some(flag) = args.next() {
        let mut value = || args.next().ok_or(format!("{flag} needs a value"));
        match flag.as_str() {
            "--server" => server = Some(value()?),
            "--user" => user = Some(value()?),
            "--channel" => channel = Some(value()?),
            "--tone-hz" => tone_hz = value()?.parse().map_err(|_| "bad --tone-hz")?,
            "--expect-hz" => expect_hz = value()?.parse().map_err(|_| "bad --expect-hz")?,
            "--pin" => pin = Some(value()?),
            "--makes-video" => makes_video = true,
            other => return Err(format!("unknown argument {other}")),
        }
    }
    Ok(Args {
        server: server.ok_or("--server is required")?,
        user: user.ok_or("--user is required")?,
        channel: channel.ok_or("--channel is required")?,
        tone_hz,
        expect_hz,
        pin,
        makes_video,
    })
}

/// The 64 hex digits of a SHA-256 pin, lowercase. Accepts colon-separated
/// pairs and a `sha256:` prefix; anything else is an error.
fn parse_pin(text: &str) -> Result<String, String> {
    let body = text.trim();
    let body = match body.split_once(':') {
        Some((kind, pin)) if kind.eq_ignore_ascii_case("sha256") => pin,
        _ => body,
    };
    let hex: String = body.chars().filter(|c| *c != ':').collect();
    if hex.len() != 64 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(
            "--pin must be a SHA-256 as 64 hex digits (colons and a sha256: prefix are accepted)"
                .into(),
        );
    }
    Ok(hex.to_ascii_lowercase())
}

/// Lowercase hex without separators.
fn bare_hex(s: &str) -> String {
    s.chars()
        .filter(char::is_ascii_hexdigit)
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

/// The transport to `addr`, with the certificate confirmed when it is the
/// pinned one (and only then).
async fn pinned_transport(
    addr: &ServerAddr,
    pins: &Arc<PinStore>,
    pin: Option<&str>,
) -> Result<Arc<Transport>, String> {
    let t = Transport::new(addr.clone(), Arc::clone(pins), TransportOptions::default())
        .map_err(|e| format!("transport: {e:?}"))?;
    if addr.is_tls() {
        let want = parse_pin(pin.ok_or("an https server needs --pin")?)?;
        match t.get("/api/v1/info", None, None).await {
            Err(TransportError::PinRejected(pending)) => {
                if bare_hex(pending.fingerprint()) != want {
                    return Err("the server's certificate is not the pinned one".into());
                }
                pins.confirm(&pending).map_err(|e| format!("pin: {e:?}"))?;
            }
            other => return Err(format!("expected a certificate to confirm, got {other:?}")),
        }
    }
    t.get("/api/v1/info", None, None)
        .await
        .map_err(|e| format!("info: {e:?}"))?;
    Ok(Arc::new(t))
}

fn ownership_text(o: CallOwnership) -> Value {
    match o {
        CallOwnership::None => json!("none"),
        CallOwnership::HeldHere(_) => json!("held_here"),
        CallOwnership::ElsewhereOnAccount { channel } => {
            json!({ "elsewhere_on_account": channel.get() })
        }
    }
}

const SHARP: ScreenShare = ScreenShare {
    source: ScreenSource::Screen { monitor: 1 },
    quality: ShareQuality::High,
    mode: ShareMode::Detail,
    fps: 30,
    cursor: true,
    copy: false,
    test: None,
};

const SMOOTH: ScreenShare = ScreenShare {
    quality: ShareQuality::Medium,
    mode: ShareMode::Motion,
    fps: 60,
    ..SHARP
};

struct Peer {
    /// How this user's own shared screen goes.
    own_screen: InfoWatch,
    screen_gives: Arc<Mutex<Option<Output>>>,
    handle: ClientHandle,
    session: SessionId,
    channel: ChannelId,
    audio: Arc<SyntheticAudio>,
    observed: Observed,
    views: VideoViews,
    watched: Mutex<Option<Watched>>,
    expect_hz: f64,
    user: String,
}

impl Peer {
    async fn join(&self) {
        let end = Instant::now() + Duration::from_secs(30);
        loop {
            match self.handle.join_voice(self.session, self.channel) {
                Ok(_) => {
                    emit("join_requested", json!({}));
                    return;
                }
                // The identity key loads after the session starts.
                Err(ClientError::VoiceNotReady) if Instant::now() < end => {
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
                Err(e) => {
                    emit("join_failed", json!({ "error": format!("{e:?}") }));
                    return;
                }
            }
        }
    }

    /// Watches the camera of `user`, or nothing.
    fn watch(&self, user: Option<UserId>) {
        let watched = user.map(|user| Watched::camera(&self.views, self.session, user));
        *self.watched() = watched;
        emit("watching", json!({ "user": user.map(UserId::get) }));
    }

    fn watched(&self) -> std::sync::MutexGuard<'_, Option<Watched>> {
        self.watched.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn report(&self) {
        let log = self.observed.snapshot();
        let last = |v: &[String]| v.iter().rev().take(8).rev().cloned().collect::<Vec<_>>();
        let notes = self.audio.notes();
        let count = |m: &std::collections::HashMap<Option<UserId>, u32>, u: Option<UserId>| {
            m.get(&u).copied().unwrap_or(0)
        };
        let heard: Vec<Value> = self
            .audio
            .heard(1000, self.expect_hz)
            .into_iter()
            .map(|h| {
                json!({
                    "user": h.user.map(UserId::get),
                    "encrypted_tracks": count(&notes.played, h.user),
                    "unencrypted_tracks": count(&notes.refused, h.user),
                    "total_samples": h.total,
                    "idle_ms": h.idle.map(|d| d.as_millis()),
                    "window_samples": h.report.samples,
                    "rms": h.report.rms,
                    "dominant_hz": h.report.dominant_hz,
                    "expected_share": h.report.expected_share,
                })
            })
            .collect();
        let heard_shared: Vec<Value> = self
            .audio
            .heard_shared(1000)
            .into_iter()
            .map(|h| {
                json!({
                    "user": h.user.map(UserId::get),
                    "sound": format!("{:?}", h.sound),
                    "idle_ms": h.idle.map(|d| d.as_millis()),
                    "left": { "hz": h.sides[0].0, "share": h.sides[0].1 },
                    "right": { "hz": h.sides[1].0, "share": h.sides[1].1 },
                })
            })
            .collect();
        let own = self.own_screen.now();
        let gives = *self
            .screen_gives
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        emit(
            "report",
            json!({
                "user": self.user,
                "ownership": ownership_text(self.handle.ownership(self.session)),
                "secured_connects": log.secured_connects,
                "states": last(&log.states),
                "errors": log.errors,
                "peers": log.peers,
                "frames_sent": self.audio.frames_sent(),
                "e2ee_ok": notes.e2ee_ok,
                "e2ee_failures": notes
                    .e2ee_failures
                    .iter()
                    .map(|(u, state, at)| json!({
                        "user": u.map(UserId::get),
                        "state": state,
                        "at_ms": at,
                    }))
                    .collect::<Vec<_>>(),
                "refused_tracks": notes.refused.values().sum::<u32>(),
                "now_ms": self.audio.now_ms(),
                "heard": heard,
                "heard_shared": heard_shared,
                "own_screen": {
                    "height": own.size.map(|s| s.height),
                    "codec": own.codec.as_deref(),
                    "gives": gives.map(|g| format!("{g:?}")),
                },
                "pictures": self.watched().as_ref().map(Watched::report),
            }),
        );
    }
}

async fn run() -> Result<(), String> {
    let args = parse_args()?;
    let password = SecretString::from(
        std::env::var("OWNCORD_INTEROP_PASSWORD").map_err(|_| "OWNCORD_INTEROP_PASSWORD")?,
    );
    let policy = AddrPolicy {
        allow_plain_loopback: true,
    };
    let addr = ServerAddr::parse(&args.server, policy).map_err(|e| format!("server: {e:?}"))?;
    let pins = Arc::new(PinStore::new(None));
    let transport = pinned_transport(&addr, &pins, args.pin.as_deref()).await?;

    // The process-wide LiveKit signalling clients, once, before any join.
    let clients = LiveKitClients::new(Arc::clone(&pins), TransportOptions::default(), policy);
    if !register_livekit_clients(&clients) {
        return Err("the LiveKit signalling clients were not registered".into());
    }

    let api: Arc<dyn SignInApi> = transport.clone();
    let signed = match sign_in(
        api,
        args.user.clone(),
        password.expose_secret().to_owned().into(),
    )
    .await
    .map_err(|e| format!("sign-in: {e:?}"))?
    {
        SignInStep::SignedIn(s) => s,
        other => return Err(format!("expected a session, got {other:?}")),
    };
    let me = signed
        .user
        .as_ref()
        .map(|u| u.id)
        .ok_or("the sign-in reply has no user")?;
    let channels: Value = serde_json::from_slice(
        &transport
            .get("/api/v1/channels", Some(&signed.token), None)
            .await
            .map_err(|e| format!("channels: {e:?}"))?,
    )
    .map_err(|e| format!("channels: {e}"))?;
    let channel = channels
        .as_array()
        .and_then(|all| {
            all.iter()
                .find(|c| c["type"] == "voice" && c["name"] == args.channel.as_str())
        })
        .and_then(|c| c["id"].as_i64())
        .and_then(ChannelId::new)
        .ok_or_else(|| format!("no voice channel {}", args.channel))?;

    // The real stack: engine on the synthetic device, client over it.
    let rt = tokio::runtime::Handle::current();
    let servers = ServerMap::new();
    let audio = SyntheticAudio::new(rt.clone(), args.tone_hz);
    let screen_gives: Arc<Mutex<_>> = Arc::default();
    let (engine, outputs) = LiveKitEngine::start(
        &rt,
        Arc::new(EngineServers(Arc::clone(&servers))),
        Devices {
            audio: audio.clone(),
            cameras: Arc::new(FakeCameras::default()),
            screens: Arc::new(ColourScreen {
                runs_on: rt.clone(),
                makes_video: args.makes_video,
                gives: screen_gives.clone(),
            }),
            sounds: Arc::new(ToneApp(rt.clone())),
        },
    );
    let views = engine.video();
    let (outputs, observed, _forwarder) = observe(outputs, |kind, text| {
        emit(kind, json!({ "text": text }));
    });
    // The client keeps each session's server in `servers` (over_transport
    // names it), as the app does.
    let client =
        Client::start_with_servers(engine, outputs, ClientTimings::default(), servers, || {})
            .map_err(|e| format!("client: {e:?}"))?;
    let handle = client.handle();
    handle.set_peer_pins(PeerPinStore::in_memory());

    let profile = format!("{}/{}", addr.key(), args.user);
    let mut params = ConnectParams::over_transport(profile, Arc::clone(&transport), signed.token);
    params.account = Some(AccountData {
        api: transport.clone(),
        keychain: Keychain::new(Arc::new(MemoryBackend::default())),
        user: me,
        host: addr.key().to_string(),
        dirs: Vec::new(),
        blobs: None,
        warm: None,
    });
    let session = handle
        .connect(params)
        .await
        .map_err(|e| format!("connect: {e:?}"))?;
    let state = handle
        .connection_state(session)
        .map_err(|e| format!("state: {e:?}"))?;
    let end = Instant::now() + Duration::from_secs(60);
    while !matches!(*state.borrow(), ConnectionState::Connected { .. }) {
        if Instant::now() > end {
            return Err("the session did not connect in 60 s".into());
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    emit(
        "ready",
        json!({ "user_id": me.get(), "channel_id": channel.get() }),
    );

    let own_screen = VideoSource {
        user: me,
        kind: VideoKind::Screen,
    };
    let peer = Peer {
        own_screen: views.watch_info(session, own_screen),
        screen_gives,
        handle: handle.clone(),
        session,
        channel,
        audio,
        observed,
        views,
        watched: Mutex::default(),
        expect_hz: args.expect_hz,
        user: args.user,
    };
    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        match line.trim() {
            "join" => peer.join().await,
            "leave" => {
                handle.leave_voice(session);
                emit("leave_requested", json!({}));
            }
            "report" => peer.report(),
            "unwatch" => peer.watch(None),
            "camera on" => handle.set_voice_camera(true),
            "camera off" => handle.set_voice_camera(false),
            "share sharp" => handle.share_screen(Some(SHARP), true),
            "share smooth" => handle.share_screen(Some(SMOOTH), true),
            "share copied" => handle.share_screen(
                Some(ScreenShare {
                    copy: true,
                    ..SHARP
                }),
                true,
            ),
            "share off" => handle.share_screen(None, false),
            "music on" => {
                handle.share_sound(SharedSound::Music, Some(SoundTarget::Everything));
            }
            "music off" => handle.share_sound(SharedSound::Music, None),
            "unlisten" => handle.listen_to_music(None),
            "unhear-screen" => handle.set_voice_watching(Vec::new()),
            "quit" => break,
            "" => {}
            other => {
                if let Some(format) = other.strip_prefix("format ") {
                    let format = SettingValue::Text(Arc::from(format));
                    if handle
                        .settings()
                        .set(registry::VIDEO_FORMAT, format)
                        .is_ok()
                    {
                        continue;
                    }
                }
                let (command, user) = other.split_once(' ').unwrap_or((other, ""));
                let user = user.parse().ok().and_then(UserId::new);
                match (command, user) {
                    ("watch", Some(user)) => peer.watch(Some(user)),
                    ("listen", Some(user)) => handle.listen_to_music(Some(user)),
                    ("hear-screen", Some(user)) => handle.set_voice_watching(vec![user]),
                    _ => emit("unknown_command", json!({ "command": other })),
                }
            }
        }
    }
    handle.leave_voice(session);
    let end = Instant::now() + Duration::from_secs(5);
    while handle.ownership(session) != CallOwnership::None && Instant::now() < end {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let report = handle.shutdown().await;
    emit("exit", json!({ "aborted": report.aborted }));
    drop(client);
    Ok(())
}

#[tokio::main]
async fn main() -> ExitCode {
    // The log goes to stderr (stdout carries the JSON lines); the harness
    // sets the filter and prints it when a case fails.
    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .with_writer(std::io::stderr)
        .with_ansi(false)
        .try_init();
    match run().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            emit("fatal", json!({ "error": e }));
            ExitCode::from(2)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEX: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";

    #[test]
    fn a_pin_is_read_with_or_without_colons_and_prefix() {
        let colons = HEX
            .as_bytes()
            .chunks(2)
            .map(|c| std::str::from_utf8(c).unwrap())
            .collect::<Vec<_>>()
            .join(":");
        for ok in [
            HEX.to_owned(),
            colons.to_uppercase(),
            format!("sha256:{HEX}"),
            format!("SHA256:{colons}"),
            format!("  {HEX}\n"),
        ] {
            assert_eq!(parse_pin(&ok).unwrap(), HEX, "{ok}");
        }
    }

    #[test]
    fn other_pin_input_is_refused() {
        for bad in [
            "",
            "abc",
            HEX.split_at(62).0,
            &format!("{HEX}00"),
            &format!("sha1:{HEX}"),
            &format!("{}zz", HEX.split_at(62).0),
            &format!("{} {}", HEX.split_at(32).0, HEX.split_at(32).1),
        ] {
            assert!(parse_pin(bad).is_err(), "{bad}");
        }
    }
}
