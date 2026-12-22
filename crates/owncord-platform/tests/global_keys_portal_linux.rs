//! Global keys against a stub GlobalShortcuts portal on a private session
//! bus: what the desktop kept is listed, a bind goes out, key events
//! arrive, and the portal leaving and coming back is survived. One test per
//! file: it points this process at its own bus.

#![cfg(target_os = "linux")]
#![expect(
    clippy::disallowed_methods,
    reason = "G-070: a test drives the runtime from its thread; tests only"
)]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]
#![allow(missing_docs, reason = "the zbus interface macro writes methods")]

use std::collections::HashMap;
use std::io::{BufRead as _, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use owncord_platform::global_keys::{
    Backend, BindError, GlobalKeys, KeyCode, KeyEvent, ShortcutNames, Watched,
};
use zbus::object_server::SignalEmitter;
use zbus::zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Value};

const DESKTOP: &str = "/org/freedesktop/portal/desktop";

type Dict = HashMap<String, OwnedValue>;
type ShortcutList = Vec<(String, HashMap<String, Value<'static>>)>;

#[derive(Default)]
struct Stub {
    session: Option<OwnedObjectPath>,
    /// Shortcut ids with the key the desktop bound.
    bound: Vec<(String, String)>,
    /// The preferred triggers of every bind.
    asked: Vec<Vec<(String, Option<String>)>>,
    cancel: bool,
    /// Binds asked for whose answer is not sent yet.
    waiting: usize,
    /// The session of the last bind: a second one on it is refused.
    bound_on: Option<String>,
}

struct PortalStub {
    stub: Arc<Mutex<Stub>>,
    rt: tokio::runtime::Handle,
}

fn shortcut_list(stub: &Stub) -> ShortcutList {
    stub.bound
        .iter()
        .map(|(id, key)| {
            let info = HashMap::from([
                ("description".to_owned(), Value::from("x")),
                ("trigger_description".to_owned(), Value::from(key.clone())),
            ]);
            (id.clone(), info)
        })
        .collect()
}

fn token(options: &Dict, key: &str) -> String {
    String::try_from(options[key].try_clone().unwrap()).unwrap()
}

/// Answers the request `options` names, from a task (the reply to the call
/// goes first), and returns its path. `sent` runs once the answer is out.
fn answer(
    rt: &tokio::runtime::Handle,
    conn: &zbus::Connection,
    sender: &str,
    options: &Dict,
    code: u32,
    results: HashMap<&'static str, Value<'static>>,
    sent: impl FnOnce() + Send + 'static,
) -> OwnedObjectPath {
    let sender = sender.trim_start_matches(':').replace('.', "_");
    let path = format!(
        "{DESKTOP}/request/{sender}/{}",
        token(options, "handle_token")
    );
    let path = OwnedObjectPath::try_from(path).unwrap();
    let (conn, at) = (conn.clone(), path.clone());
    rt.spawn(async move {
        conn.emit_signal(
            None::<zbus::names::BusName<'_>>,
            &at,
            "org.freedesktop.portal.Request",
            "Response",
            &(code, results),
        )
        .await
        .unwrap();
        sent();
    });
    path
}

#[zbus::interface(name = "org.freedesktop.portal.GlobalShortcuts")]
impl PortalStub {
    #[zbus(property, name = "version")]
    fn version(&self) -> u32 {
        2
    }

    async fn create_session(
        &self,
        options: Dict,
        #[zbus(header)] header: zbus::message::Header<'_>,
        #[zbus(connection)] conn: &zbus::Connection,
    ) -> OwnedObjectPath {
        let sender = header.sender().unwrap().to_string();
        let unique = sender.trim_start_matches(':').replace('.', "_");
        let session = format!(
            "{DESKTOP}/session/{unique}/{}",
            token(&options, "session_handle_token")
        );
        self.stub.lock().unwrap().session = Some(session.clone().try_into().unwrap());
        let results = HashMap::from([("session_handle", Value::from(session))]);
        answer(&self.rt, conn, &sender, &options, 0, results, || {})
    }

    async fn list_shortcuts(
        &self,
        _session: ObjectPath<'_>,
        options: Dict,
        #[zbus(header)] header: zbus::message::Header<'_>,
        #[zbus(connection)] conn: &zbus::Connection,
    ) -> OwnedObjectPath {
        let list = shortcut_list(&self.stub.lock().unwrap());
        let results = HashMap::from([("shortcuts", Value::from(list))]);
        answer(
            &self.rt,
            conn,
            header.sender().unwrap(),
            &options,
            0,
            results,
            || {},
        )
    }

    async fn bind_shortcuts(
        &self,
        session: ObjectPath<'_>,
        shortcuts: Vec<(String, Dict)>,
        _parent: String,
        options: Dict,
        #[zbus(header)] header: zbus::message::Header<'_>,
        #[zbus(connection)] conn: &zbus::Connection,
    ) -> OwnedObjectPath {
        let (code, list) = {
            let mut stub = self.stub.lock().unwrap();
            stub.waiting += 1;
            stub.asked.push(
                shortcuts
                    .iter()
                    .map(|(id, info)| {
                        let key = info.contains_key("preferred_trigger");
                        (id.clone(), key.then(|| token(info, "preferred_trigger")))
                    })
                    .collect(),
            );
            let again = stub.bound_on.replace(session.to_string()) == Some(session.to_string());
            if again {
                (2, Vec::new())
            } else if stub.cancel {
                (1, Vec::new())
            } else {
                stub.bound = [
                    ("push-to-talk", "F9"),
                    ("toggle-mute", "Ctrl+Shift+M"),
                    ("toggle-deafen", "Ctrl+Shift+D"),
                ]
                .map(|(i, k)| (i.to_owned(), k.to_owned()))
                .to_vec();
                (0, shortcut_list(&stub))
            }
        };
        let results = HashMap::from([("shortcuts", Value::from(list))]);
        answer(
            &self.rt,
            conn,
            header.sender().unwrap(),
            &options,
            code,
            results,
            {
                let stub = Arc::clone(&self.stub);
                move || stub.lock().unwrap().waiting -= 1
            },
        )
    }

    #[zbus(signal)]
    async fn activated(
        emitter: &SignalEmitter<'_>,
        session: ObjectPath<'_>,
        id: &str,
        timestamp: u64,
        options: HashMap<&str, Value<'_>>,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn deactivated(
        emitter: &SignalEmitter<'_>,
        session: ObjectPath<'_>,
        id: &str,
        timestamp: u64,
        options: HashMap<&str, Value<'_>>,
    ) -> zbus::Result<()>;
}

async fn serve(stub: &Arc<Mutex<Stub>>) -> zbus::Connection {
    zbus::connection::Builder::session()
        .unwrap()
        .serve_at(
            DESKTOP,
            PortalStub {
                stub: Arc::clone(stub),
                rt: tokio::runtime::Handle::current(),
            },
        )
        .unwrap()
        .name("org.freedesktop.portal.Desktop")
        .unwrap()
        .build()
        .await
        .unwrap()
}

async fn press(conn: &zbus::Connection, stub: &Mutex<Stub>, id: &str, down: bool) {
    let session = stub.lock().unwrap().session.clone().unwrap();
    let emitter = SignalEmitter::new(conn, DESKTOP).unwrap();
    let options = HashMap::new();
    if down {
        PortalStub::activated(&emitter, session.as_ref(), id, 1, options).await
    } else {
        PortalStub::deactivated(&emitter, session.as_ref(), id, 1, options).await
    }
    .unwrap();
}

struct Bus(Child);

impl Drop for Bus {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Starts a private session bus and points this process at it.
fn private_bus() -> Bus {
    let mut child = Command::new("dbus-daemon")
        .args(["--session", "--nofork", "--print-address=1"])
        .stdout(Stdio::piped())
        .spawn()
        .expect("dbus-daemon is installed (CI installs it)");
    let mut address = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut address)
        .unwrap();
    // SAFETY: the only test in this binary sets this before it starts any
    // thread that reads the environment.
    unsafe { std::env::set_var("DBUS_SESSION_BUS_ADDRESS", address.trim()) };
    // SAFETY: as above.
    unsafe { std::env::set_var("WAYLAND_DISPLAY", "wayland-test") };
    Bus(child)
}

async fn until(what: &str, mut f: impl FnMut() -> bool) {
    tokio::time::timeout(Duration::from_secs(20), async {
        while !f() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("timed out waiting for {what}"));
}

#[test]
fn the_portal_binds_reports_keys_and_may_come_back() {
    let _bus = private_bus();
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        let stub = Arc::new(Mutex::new(Stub {
            cancel: true,
            ..Stub::default()
        }));
        let conn = serve(&stub).await;
        let seen = Arc::new(Mutex::new(Vec::new()));
        let s = Arc::clone(&seen);
        let keys = GlobalKeys::start(
            "com.owncord.test",
            ShortcutNames {
                push_to_talk: "Push-to-talk".into(),
                mute: "Mute".into(),
                deafen: "Deafen".into(),
            },
            move |e| s.lock().unwrap().push(e),
        );
        let status = keys.status();
        until("portal", || status.borrow().backend == Backend::Portal).await;
        assert!(status.borrow().can_configure);
        assert!(!status.borrow().push_to_talk_works(), "nothing bound yet");

        let watched = Watched {
            push_to_talk: KeyCode::push_to_talk(0x78),
            mute: KeyCode::shortcut(i32::from(b'M')),
            deafen: KeyCode::shortcut(i32::from(b'D')),
        };
        keys.watch(watched);
        assert_eq!(keys.bind(watched).await, Err(BindError::Cancelled));
        stub.lock().unwrap().cancel = false;
        assert_eq!(keys.bind(watched).await, Ok(()));
        assert!(status.borrow().push_to_talk_works());
        assert_eq!(
            stub.lock().unwrap().asked[1],
            [
                ("push-to-talk".to_owned(), Some("F9".to_owned())),
                ("toggle-mute".to_owned(), Some("CTRL+SHIFT+m".to_owned())),
                ("toggle-deafen".to_owned(), Some("CTRL+SHIFT+d".to_owned())),
            ]
        );

        press(&conn, &stub, "push-to-talk", true).await;
        until("press", || !seen.lock().unwrap().is_empty()).await;
        press(&conn, &stub, "toggle-mute", true).await;
        until("mute", || seen.lock().unwrap().len() == 2).await;

        // The portal goes away with the key down, and comes back.
        conn.close().await.unwrap();
        until("release", || {
            *seen.lock().unwrap()
                == [
                    KeyEvent::PushToTalk(true),
                    KeyEvent::Mute,
                    KeyEvent::PushToTalk(false),
                ]
        })
        .await;
        until("gone", || status.borrow().backend == Backend::None).await;
        stub.lock().unwrap().bound.clear();
        let conn = serve(&stub).await;
        until("bound again", || status.borrow().push_to_talk_works()).await;
        press(&conn, &stub, "push-to-talk", true).await;
        until("press again", || seen.lock().unwrap().len() == 4).await;
        press(&conn, &stub, "push-to-talk", false).await;
        until("release again", || seen.lock().unwrap().len() == 5).await;

        // Turned down with shortcuts bound: those are asked for once more,
        // and turned down again they are not, also not by a new portal.
        let asked = || stub.lock().unwrap().asked.len();
        let before = asked();
        stub.lock().unwrap().cancel = true;
        assert_eq!(keys.bind(watched).await, Err(BindError::Cancelled));
        until("the earlier ones", || asked() == before + 2).await;
        // A press sent after the last answer: once it is seen, so is that.
        until("the answer", || stub.lock().unwrap().waiting == 0).await;
        press(&conn, &stub, "toggle-mute", true).await;
        until("mute again", || seen.lock().unwrap().len() == 6).await;
        conn.close().await.unwrap();
        until("gone again", || status.borrow().backend == Backend::None).await;
        let _conn = serve(&stub).await;
        until("back", || status.borrow().backend == Backend::Portal).await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(asked(), before + 2);
        drop(keys);
    });
}
