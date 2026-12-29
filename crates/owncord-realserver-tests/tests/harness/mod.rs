//! The real-server harness: starts the pinned OwnCord server in a fresh
//! directory, seeds it through its own first-run setup and REST API, and
//! drives `owncord-client` against it over real TLS sockets.

mod device;
mod livekit;
pub mod raw;
mod settled;

pub use device::Device;
pub use livekit::LiveKit;
use livekit::{dump, show_logs};

use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use hmac::{Hmac, KeyInit, Mac};

use owncord_proto::ChannelId;
use owncord_transport::{
    AddrPolicy, PinStore, ServerAddr, Transport, TransportError, TransportOptions,
};

use secrecy::SecretString;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::{Child, Command};
use tokio::task::JoinHandle;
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

/// How often a program is started again because something else took its port
/// (G-901).
const NEW_PORTS: usize = 3;

static NEXT_DIR: AtomicUsize = AtomicUsize::new(0);

/// A program with its stdout and stderr collected into a log.
struct Logged {
    child: Child,
    log: Arc<Mutex<Vec<String>>>,
    readers: Vec<JoinHandle<()>>,
}

/// Spawns `bin` in `dir`.
fn spawn_logged(bin: &str, args: &[&str], dir: &std::path::Path) -> Logged {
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
    let outs = [
        Box::new(child.stdout.take().unwrap()) as Box<dyn tokio::io::AsyncRead + Unpin + Send>,
        Box::new(child.stderr.take().unwrap()),
    ];
    let readers = outs.map(|out| {
        let log = Arc::clone(&log);
        tokio::spawn(async move {
            let mut lines = BufReader::new(out).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                log.lock().unwrap().push(line);
            }
        })
    });
    Logged {
        child,
        log,
        readers: readers.into(),
    }
}

impl Logged {
    /// Waits until the log is `ready`: the program runs. `false` when a port
    /// it was given is taken; whether it ended or still tries to get it, it is
    /// to be started with others.
    async fn runs(&mut self, what: &str, mut ready: impl FnMut(&[String]) -> bool) -> bool {
        let end = Instant::now() + Duration::from_secs(30);
        loop {
            let ended = self.child.try_wait().unwrap();
            if ended.is_some() {
                for reader in self.readers.drain(..) {
                    reader.await.unwrap();
                }
            }
            {
                let log = self.log.lock().unwrap();
                if log.iter().any(|l| l.contains("address already in use")) {
                    return false;
                }
                if ended.is_none() && ready(&log) {
                    return true;
                }
            }
            if let Some(status) = ended {
                panic!("{what} exited at start: {status}");
            }
            assert!(Instant::now() < end, "{what} did not start in 30 s");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// Kills it; `what` names its log, which is shown when a test failed.
    fn stop(&mut self, what: &str) {
        let _ = self.child.start_kill();
        if show_logs() {
            dump(what, &self.log);
        }
    }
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

/// One running server, killed and its directory removed on drop.
pub struct Server {
    process: Logged,
    dir: PathBuf,
    /// The HTTPS port on 127.0.0.1.
    pub port: u16,
    /// The certificate fingerprint the start-up banner printed.
    pub fingerprint: String,
    setup_token: String,
    /// Dropped after the server (field order).
    livekit: Option<LiveKit>,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.process.stop("server");
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn server_bin() -> String {
    std::env::var(SERVER_BIN_ENV)
        .unwrap_or_else(|_| panic!("{SERVER_BIN_ENV} is not set: run scripts/realserver.sh test"))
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
        Self::start_on(free_port(), None).await
    }

    /// As [`Server::start`], with a `livekit-server` of its own (the
    /// binary named by [`LIVEKIT_BIN_ENV`]) so voice joins are served.
    pub async fn start_with_voice() -> Self {
        Self::start_on(free_port(), Some(LiveKit::start().await)).await
    }

    /// Starts it on `port`, or on another when that is taken.
    pub async fn start_on(port: u16, livekit: Option<LiveKit>) -> Self {
        let mut server = Self::spawn(port, livekit);
        for _ in 0..NEW_PORTS {
            if server.runs().await {
                return server;
            }
            let livekit = server.livekit.take();
            server = Self::spawn(free_port(), livekit);
        }
        assert!(server.runs().await, "every port of the server was taken");
        server
    }

    /// Waits until it listens and printed what the harness needs.
    async fn runs(&mut self) -> bool {
        let (fingerprint, token) = (&mut self.fingerprint, &mut self.setup_token);
        let ready = |log: &[String]| {
            for line in log {
                if let Some(fp) = after(line, "Certificate") {
                    *fingerprint = fp.to_ascii_lowercase();
                }
                if let Some(t) = after(line, "Setup token") {
                    *token = t.to_owned();
                }
            }
            let listening = log.iter().any(|l| l.contains("server starting"));
            listening && !fingerprint.is_empty() && !token.is_empty()
        };
        self.process.runs("the server", ready).await
    }

    fn spawn(port: u16, livekit: Option<LiveKit>) -> Self {
        let bin = server_bin();
        let dir = fresh_dir("server");
        std::fs::create_dir_all(dir.join("data")).unwrap();
        std::fs::write(
            dir.join("config.yaml"),
            config(port, livekit.as_ref().map(|l| l.port)),
        )
        .unwrap();
        Self {
            process: spawn_logged(&bin, &[], &dir),
            dir,
            port,
            fingerprint: String::new(),
            setup_token: String::new(),
            livekit,
        }
    }

    /// Asks the server to stop, which it announces to its clients first.
    pub async fn terminate(&self) {
        let pid = self.process.child.id().expect("it runs").to_string();
        let sent = Command::new("kill").args(["-TERM", &pid]).status().await;
        assert!(sent.unwrap().success());
    }

    /// Stops the server, by asking or without a word, and starts it again on
    /// its data and its port.
    pub async fn restart(&mut self, ask: bool) {
        if ask {
            self.terminate().await;
        } else {
            self.process.child.start_kill().unwrap();
        }
        self.process.child.wait().await.unwrap();
        self.process = spawn_logged(&server_bin(), &[], &self.dir);
        assert!(self.runs().await, "the port of the server was taken");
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

/// Asserts ids are strictly increasing (no duplicate, no reorder).
pub fn assert_strictly_increasing(ids: &[i64]) {
    assert!(
        ids.windows(2).all(|w| w[0] < w[1]),
        "rows out of order or duplicated: {ids:?}"
    );
}
