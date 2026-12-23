//! The real-server harness: starts the pinned OwnCord server in a fresh
//! directory, seeds it through its own first-run setup and REST API, and
//! drives `owncord-client` against it over real TLS sockets.

pub mod raw;

use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use hmac::{Hmac, KeyInit, Mac};
use owncord_client::{Client, ClientHandle, ClientTimings, ConnectParams};
use owncord_core::{
    ConnectionState, DeltaGroup, DeltaView, SessionHandle, VisiblePanes, WindowKey,
};
use owncord_core::{MessageRow, RowState};
use owncord_proto::{ChannelId, SessionId, UserId};
use owncord_transport::{
    AddrPolicy, PinStore, ServerAddr, Transport, TransportError, TransportOptions,
};
use owncord_voice_api::{
    CallOwnership, FakeVoiceEngine, VoiceDirective, output_channel, test_security,
};
use secrecy::SecretString;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::{Child, Command};
use tokio::time::Instant;

/// The environment variable naming the server binary.
pub const SERVER_BIN_ENV: &str = "OWNCORD_SERVER_BIN";

/// The environment variable naming the `livekit-server` binary (voice
/// scenarios only).
pub const LIVEKIT_BIN_ENV: &str = "OWNCORD_LIVEKIT_BIN";

const LIVEKIT_KEY: &str = "realserverkey";
const LIVEKIT_SECRET: &str = "realserver-test-secret-0123456789abcdef";

/// Every seeded account's password (meets the server's strength rules).
pub const PASSWORD: &str = "Real-Server-Pass-7!";

/// How long a scenario waits for one condition.
pub const WAIT: Duration = Duration::from_secs(60);

static NEXT_DIR: AtomicUsize = AtomicUsize::new(0);

/// Spawns `bin` in `dir` with stdout and stderr collected into a log.
fn spawn_logged(
    bin: &str,
    args: &[&str],
    dir: &std::path::Path,
) -> (Child, Arc<Mutex<Vec<String>>>) {
    let mut child = Command::new(bin)
        .args(args)
        .current_dir(dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap_or_else(|e| panic!("cannot start {bin}: {e}"));
    let log = Arc::new(Mutex::new(Vec::new()));
    for out in [
        Box::new(child.stdout.take().unwrap()) as Box<dyn tokio::io::AsyncRead + Unpin + Send>,
        Box::new(child.stderr.take().unwrap()),
    ] {
        let log = Arc::clone(&log);
        tokio::spawn(async move {
            let mut lines = BufReader::new(out).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                log.lock().unwrap().push(line);
            }
        });
    }
    (child, log)
}

fn fresh_dir(kind: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .subsec_nanos();
    let dir = std::env::temp_dir().join(format!(
        "owncord-realserver-{kind}-{}-{}-{nanos}",
        std::process::id(),
        NEXT_DIR.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A `livekit-server` of this test only, on its own loopback ports. No
/// client joins its rooms (the engine is `FakeVoiceEngine`), so it opens no
/// media ports; OwnCord checks its health and issues tokens for it.
pub struct LiveKit {
    child: Child,
    dir: PathBuf,
    port: u16,
    log: Arc<Mutex<Vec<String>>>,
}

impl Drop for LiveKit {
    fn drop(&mut self) {
        let _ = self.child.start_kill();
        if show_logs() {
            dump("livekit", &self.log);
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl LiveKit {
    async fn start() -> Self {
        let bin = std::env::var(LIVEKIT_BIN_ENV).unwrap_or_else(|_| {
            panic!("{LIVEKIT_BIN_ENV} is not set: run scripts/realserver.sh test")
        });
        let dir = fresh_dir("livekit");
        let (port, tcp) = (free_port(), free_port());
        // Media ports are only bound when a participant joins, which never
        // happens here; spread the ranges anyway.
        let udp = 40_000 + (port % 200) * 50;
        let config = format!(
            r#"port: {port}
bind_addresses: ["127.0.0.1"]
rtc:
  tcp_port: {tcp}
  port_range_start: {udp}
  port_range_end: {}
  use_external_ip: false
  node_ip: 127.0.0.1
keys:
  {LIVEKIT_KEY}: {LIVEKIT_SECRET}
"#,
            udp + 49
        );
        std::fs::write(dir.join("livekit.yaml"), config).unwrap();
        let (child, log) = spawn_logged(&bin, &["--config", "livekit.yaml"], &dir);
        let mut lk = Self {
            child,
            dir,
            port,
            log,
        };
        let end = Instant::now() + Duration::from_secs(30);
        while !lk
            .log
            .lock()
            .unwrap()
            .iter()
            .any(|l| l.contains("starting LiveKit server"))
        {
            if let Ok(Some(status)) = lk.child.try_wait() {
                panic!("livekit-server exited at start: {status}");
            }
            assert!(Instant::now() < end, "livekit-server did not start in 30 s");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        lk
    }
}

/// Logs are printed when a test fails, or always with
/// `OWNCORD_REALSERVER_LOGS=1`.
fn show_logs() -> bool {
    std::thread::panicking() || std::env::var_os("OWNCORD_REALSERVER_LOGS").is_some()
}

fn dump(what: &str, log: &Mutex<Vec<String>>) {
    let log = log.lock().unwrap();
    let skip = log.len().saturating_sub(400);
    eprintln!("---- {what} log (last {} lines) ----", log.len() - skip);
    for line in &log[skip..] {
        eprintln!("{line}");
    }
}

/// One running server, killed and its directory removed on drop.
pub struct Server {
    child: Child,
    dir: PathBuf,
    /// The HTTPS port on 127.0.0.1.
    pub port: u16,
    /// The certificate fingerprint the start-up banner printed.
    pub fingerprint: String,
    setup_token: String,
    log: Arc<Mutex<Vec<String>>>,
    /// Dropped after the server (field order).
    _livekit: Option<LiveKit>,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.start_kill();
        if show_logs() {
            dump("server", &self.log);
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn free_port() -> u16 {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    l.local_addr().unwrap().port()
}

fn config(port: u16, livekit: Option<u16>) -> String {
    // Documented keys only (OwnCord docs/server-configuration.md). The
    // sign-in limits are per IP and every client here is 127.0.0.1, so the
    // documented multiplier for shared addresses is raised. LiveKit is
    // never downloaded: the voice scenarios start their own (signalling
    // only, no media), the others run without it.
    let voice = match livekit {
        Some(lk) => format!(
            r#"voice:
  livekit_url: "ws://127.0.0.1:{lk}"
  livekit_api_key: "{LIVEKIT_KEY}"
  livekit_api_secret: "{LIVEKIT_SECRET}"
  auto_download_livekit: false
"#
        ),
        None => "voice:\n  auto_download_livekit: false\n".to_owned(),
    };
    format!(
        r#"server:
  port: {port}
  bind_address: "127.0.0.1"
  name: "realserver-scenarios"
  data_dir: "data"
database:
  type: "sqlite"
  path: "data/chatserver.db"
tls:
  mode: "self_signed"
  cert_file: "data/cert.pem"
  key_file: "data/key.pem"
upload:
  storage_dir: "data/uploads"
security:
  auth_rate_limit_multiplier: 100
{voice}"#
    )
}

fn after<'a>(line: &'a str, label: &str) -> Option<&'a str> {
    let at = line.find(label)?;
    line[at + label.len()..].split_whitespace().next()
}

impl Server {
    /// Starts the binary named by [`SERVER_BIN_ENV`] without voice and
    /// waits until it listens and printed its setup token.
    pub async fn start() -> Self {
        Self::start_inner(None).await
    }

    /// As [`Server::start`], with a `livekit-server` of its own (the
    /// binary named by [`LIVEKIT_BIN_ENV`]) so voice joins are served.
    pub async fn start_with_voice() -> Self {
        Self::start_inner(Some(LiveKit::start().await)).await
    }

    async fn start_inner(livekit: Option<LiveKit>) -> Self {
        let bin = std::env::var(SERVER_BIN_ENV).unwrap_or_else(|_| {
            panic!("{SERVER_BIN_ENV} is not set: run scripts/realserver.sh test")
        });
        let dir = fresh_dir("server");
        std::fs::create_dir_all(dir.join("data")).unwrap();
        let port = free_port();
        std::fs::write(
            dir.join("config.yaml"),
            config(port, livekit.as_ref().map(|l| l.port)),
        )
        .unwrap();
        let (child, log) = spawn_logged(&bin, &[], &dir);
        let mut server = Self {
            child,
            dir,
            port,
            fingerprint: String::new(),
            setup_token: String::new(),
            log,
            _livekit: livekit,
        };
        let end = Instant::now() + Duration::from_secs(30);
        loop {
            {
                let log = server.log.lock().unwrap();
                for line in log.iter() {
                    if let Some(fp) = after(line, "Certificate") {
                        server.fingerprint = fp.to_ascii_lowercase();
                    }
                    if let Some(t) = after(line, "Setup token") {
                        server.setup_token = t.to_owned();
                    }
                }
                let listening = log.iter().any(|l| l.contains("server starting"));
                if listening && !server.fingerprint.is_empty() && !server.setup_token.is_empty() {
                    break;
                }
            }
            if let Ok(Some(status)) = server.child.try_wait() {
                panic!("the server exited at start: {status}");
            }
            assert!(Instant::now() < end, "the server did not start in 30 s");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        server
    }

    /// A transport to `127.0.0.1:port` (the server, or a relay in front of
    /// it) after the trust-on-first-use pin flow: the first request is
    /// refused with the certificate to confirm, whose fingerprint must be
    /// the one the server printed.
    pub async fn transport(&self, port: u16) -> Arc<Transport> {
        let addr =
            ServerAddr::parse(&format!("https://127.0.0.1:{port}"), AddrPolicy::default()).unwrap();
        let pins = Arc::new(PinStore::new(None));
        let t = Transport::new(addr, Arc::clone(&pins), TransportOptions::default()).unwrap();
        // The listener is up once "server starting" is logged, but give
        // the accept loop a moment on a slow runner.
        let end = Instant::now() + Duration::from_secs(10);
        let pending = loop {
            match t.get("/api/v1/info", None, None).await {
                Err(TransportError::PinRejected(p)) => break p,
                Err(TransportError::Connect) if Instant::now() < end => {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
                other => panic!("expected a certificate to confirm, got {other:?}"),
            }
        };
        assert_eq!(
            pending.fingerprint(),
            self.fingerprint,
            "the certificate is the one the server printed"
        );
        assert!(!pending.is_change(), "first use, not a change");
        pins.confirm(&pending).unwrap();
        t.get("/api/v1/info", None, None).await.unwrap();
        Arc::new(t)
    }

    /// Sets the owner up (first-run setup, which also creates the default
    /// `general` text and `General` voice channels and an invite). Returns
    /// the owner's token and the invite code.
    pub async fn set_up_owner(&self, t: &Transport) -> (SecretString, String) {
        let setup = post(
            t,
            "/admin/api/setup",
            &json!({
                "setup_token": self.setup_token,
                "username": "owner",
                "password": PASSWORD,
                "wizard": { "recovery_kit": false },
            }),
            None,
        )
        .await;
        let owner = SecretString::from(setup["token"].as_str().unwrap().to_owned());
        (owner, setup["invite_code"].as_str().unwrap().to_owned())
    }

    /// Seeds the server: the owner, then `alice`, `bob` and `dave` with the
    /// invite, and `carol` with TOTP enrolled.
    pub async fn seed(&self) -> Seeded {
        let t = self.transport(self.port).await;
        let (owner, invite) = self.set_up_owner(&t).await;
        for name in ["alice", "bob", "carol", "dave"] {
            post(
                &t,
                "/api/v1/auth/register",
                &json!({ "username": name, "password": PASSWORD, "invite_code": invite }),
                None,
            )
            .await;
        }
        let channels: Value =
            serde_json::from_slice(&t.get("/api/v1/channels", Some(&owner), None).await.unwrap())
                .unwrap();
        let find = |kind: &str, name: &str| {
            let c = channels
                .as_array()
                .unwrap()
                .iter()
                .find(|c| c["type"] == kind && c["name"] == name)
                .unwrap_or_else(|| panic!("no {kind} channel {name}: {channels}"));
            ChannelId::new(c["id"].as_i64().unwrap()).unwrap()
        };
        let general = find("text", "general");
        let voice = find("voice", "General");

        // TOTP for carol: enable, read the secret from the otpauth URI,
        // confirm with a code made from it.
        let carol = match owncord_client::sign_in(t.clone(), "carol".into(), PASSWORD.into())
            .await
            .unwrap()
        {
            owncord_client::SignInStep::SignedIn(s) => s.token,
            other => panic!("carol has no TOTP yet: {other:?}"),
        };
        let enable = post(
            &t,
            "/api/v1/users/me/totp/enable",
            &json!({ "password": PASSWORD }),
            Some(&carol),
        )
        .await;
        let uri = enable["qr_uri"].as_str().unwrap();
        let secret = uri
            .split(['?', '&'])
            .find_map(|p| p.strip_prefix("secret="))
            .unwrap();
        let totp_secret = data_encoding::BASE32_NOPAD
            .decode(secret.trim_end_matches('=').as_bytes())
            .unwrap();
        let step = totp_step();
        post(
            &t,
            "/api/v1/users/me/totp/confirm",
            &json!({ "password": PASSWORD, "code": totp(&totp_secret, step) }),
            Some(&carol),
        )
        .await;
        Seeded {
            general,
            voice,
            totp_secret,
            totp_used_step: step,
        }
    }
}

/// What [`Server::seed`] created.
pub struct Seeded {
    /// The default text channel.
    pub general: ChannelId,
    /// The default voice channel.
    pub voice: ChannelId,
    /// carol's TOTP secret.
    pub totp_secret: Vec<u8>,
    /// The time step whose code confirmed the enrolment (a code is
    /// accepted once).
    pub totp_used_step: u64,
}

/// `POST`s `body` and returns the reply, which must be a success.
pub async fn post(t: &Transport, path: &str, body: &Value, bearer: Option<&SecretString>) -> Value {
    let reply = t
        .post_json(path, body, bearer, None)
        .await
        .unwrap_or_else(|e| panic!("POST {path}: {e:?}"));
    if reply.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&reply).unwrap()
    }
}

/// The current RFC 6238 time step (30 s).
pub fn totp_step() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
        / 30
}

/// The six-digit RFC 6238 code (HMAC-SHA1) of `step`.
pub fn totp(secret: &[u8], step: u64) -> String {
    let mut mac = Hmac::<sha1::Sha1>::new_from_slice(secret).unwrap();
    mac.update(&step.to_be_bytes());
    let digest = mac.finalize().into_bytes();
    let offset = usize::from(digest[19] & 0x0f);
    let bin = (u32::from(digest[offset]) & 0x7f) << 24
        | u32::from(digest[offset + 1]) << 16
        | u32::from(digest[offset + 2]) << 8
        | u32::from(digest[offset + 3]);
    format!("{:06}", bin % 1_000_000)
}

/// Signs in with a password (no TOTP).
pub async fn password_sign_in(t: &Arc<Transport>, user: &str) -> SecretString {
    match owncord_client::sign_in(t.clone(), user.into(), PASSWORD.into())
        .await
        .unwrap()
    {
        owncord_client::SignInStep::SignedIn(s) => s.token,
        other => panic!("{user}: expected a session, got {other:?}"),
    }
}

/// Polls `f` every 20 ms until it holds, at most [`WAIT`].
pub async fn until(what: &str, mut f: impl FnMut() -> bool) {
    let end = Instant::now() + WAIT;
    while !f() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// One desktop client: its own `Client`, fake voice engine and the
/// reference view of what its UI would show.
pub struct Device {
    pub name: &'static str,
    pub client: Client,
    pub engine: Arc<FakeVoiceEngine>,
    pub view: DeltaView,
    pub groups: Vec<DeltaGroup>,
    pub sid: Option<SessionId>,
}

impl Device {
    /// A client with default timings.
    pub fn new(name: &'static str) -> Self {
        let (tx, rx) = output_channel();
        let engine = Arc::new(FakeVoiceEngine::new(tx));
        let client = Client::start(engine.clone(), rx, ClientTimings::default(), || {}).unwrap();
        Self {
            name,
            client,
            engine,
            view: DeltaView::default(),
            groups: Vec::new(),
            sid: None,
        }
    }

    pub fn h(&self) -> ClientHandle {
        self.client.handle()
    }

    pub fn sid(&self) -> SessionId {
        self.sid.unwrap()
    }

    pub fn session(&self) -> SessionHandle {
        self.h().session(self.sid()).unwrap()
    }

    /// Connects over `t` with `token`, shows `channel` in the main pane and
    /// waits until connected.
    pub async fn connect(&mut self, t: Arc<Transport>, token: SecretString, channel: ChannelId) {
        let h = self.h();
        let me: Value =
            serde_json::from_slice(&t.get("/api/v1/auth/me", Some(&token), None).await.unwrap())
                .unwrap();
        let me = UserId::new(me["id"].as_i64().unwrap()).unwrap();
        let profile = format!("{}/{}", t.addr().key(), self.name);
        let sid = h
            .connect(ConnectParams::over_transport(profile, t, token))
            .await
            .unwrap();
        self.sid = Some(sid);
        h.set_voice_security(sid, test_security(me)).unwrap();
        h.navigate(VisiblePanes {
            session_id: Some(sid),
            main_channel: Some(channel),
            window_focused: true,
            main_at_bottom: true,
            ..VisiblePanes::default()
        });
        self.wait_connected().await;
    }

    pub fn state(&self) -> ConnectionState {
        self.h()
            .connection_state(self.sid())
            .unwrap()
            .borrow()
            .clone()
    }

    pub fn connected(&self) -> bool {
        matches!(self.state(), ConnectionState::Connected { .. })
    }

    pub async fn wait_connected(&self) {
        let st = self.h().connection_state(self.sid()).unwrap();
        let name = self.name;
        until(&format!("{name} connected"), || {
            let s = st.borrow().clone();
            assert!(
                !matches!(s, ConnectionState::Terminal(_) | ConnectionState::Paused(_)),
                "{name}: {s:?}"
            );
            matches!(s, ConnectionState::Connected { .. })
        })
        .await;
    }

    /// Applies every pending delta group to the view.
    pub fn pump(&mut self) {
        let groups = self.h().deltas().take_all();
        self.view.apply_all(groups.iter());
        self.groups.extend(groups);
    }

    /// The rows of a channel's window.
    pub fn rows(&mut self, channel: ChannelId) -> Vec<Arc<MessageRow>> {
        self.pump();
        self.view
            .windows
            .get(&WindowKey(channel))
            .cloned()
            .unwrap_or_default()
    }

    /// The server ids of a channel's delivered rows.
    pub fn ids(&mut self, channel: ChannelId) -> Vec<i64> {
        self.pump();
        self.view.server_ids(WindowKey(channel))
    }

    /// The rows whose text is `content`.
    pub fn with_content(&mut self, channel: ChannelId, content: &str) -> Vec<Arc<MessageRow>> {
        self.rows(channel)
            .into_iter()
            .filter(|r| &*r.content == content)
            .collect()
    }

    /// Waits until a delivered row with `content` is in the window.
    pub async fn wait_delivered(&mut self, channel: ChannelId, content: &str) {
        let end = Instant::now() + WAIT;
        loop {
            if self
                .with_content(channel, content)
                .iter()
                .any(|r| r.state == RowState::Delivered && r.server_id().is_some())
            {
                return;
            }
            assert!(
                Instant::now() < end,
                "{}: timed out waiting for {content:?}",
                self.name
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// Sends a message and waits until the outbox accepted it.
    pub async fn send(&self, channel: ChannelId, content: &str) -> owncord_proto::ClientMessageId {
        let ticket = self
            .h()
            .send_message(self.sid(), channel, content.to_owned())
            .unwrap();
        ticket.result.await.unwrap().unwrap()
    }

    pub fn ownership(&self) -> CallOwnership {
        self.h().ownership(self.sid())
    }

    /// `Connect` directives the engine received.
    pub fn engine_connects(&self) -> usize {
        self.engine
            .directives()
            .iter()
            .filter(|d| matches!(d, VoiceDirective::Connect { .. }))
            .count()
    }

    /// No frame failed typed decode and no frame type was unknown: the
    /// client and the server agree on the protocol for everything seen.
    pub fn assert_protocol_clean(&self) {
        let c = self.session();
        let c = c.counters();
        assert_eq!(
            c.decode_failures.load(Ordering::Relaxed),
            0,
            "{}: frames failed typed decode",
            self.name
        );
        assert_eq!(
            c.unknown_types.load(Ordering::Relaxed),
            0,
            "{}: frames of an unknown type",
            self.name
        );
    }

    pub async fn shutdown(self) {
        let report = self.h().shutdown().await;
        assert!(!report.aborted, "{}: shutdown aborted tasks", self.name);
    }
}

/// Asserts ids are strictly increasing (no duplicate, no reorder).
pub fn assert_strictly_increasing(ids: &[i64]) {
    assert!(
        ids.windows(2).all(|w| w[0] < w[1]),
        "rows out of order or duplicated: {ids:?}"
    );
}
