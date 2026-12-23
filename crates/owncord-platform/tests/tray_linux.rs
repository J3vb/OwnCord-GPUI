//! The Linux tray against a stub StatusNotifierWatcher on a private
//! session bus (design note section 8): the item registers, Activate and
//! the menu's Quit are reported, and the tray host leaving and coming back
//! is reported. One test per file: it points this process at its own bus.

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

use std::collections::HashMap;
use std::io::{BufRead as _, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, sync_channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use owncord_platform::tray::{LinuxTray, TrayEntry, TrayEntryKind, TrayEvent, TrayIcon, TrayState};
use zbus::zvariant::{OwnedValue, Value};

const WATCHER: &str = "org.kde.StatusNotifierWatcher";

struct Watcher {
    items: Arc<Mutex<Vec<String>>>,
}

#[zbus::interface(name = "org.kde.StatusNotifierWatcher")]
impl Watcher {
    fn register_status_notifier_item(&self, service: String) {
        self.items.lock().unwrap().push(service);
    }

    fn register_status_notifier_host(&self, _service: String) {}

    #[zbus(property)]
    fn is_status_notifier_host_registered(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn protocol_version(&self) -> i32 {
        0
    }

    #[zbus(property)]
    fn registered_status_notifier_items(&self) -> Vec<String> {
        self.items.lock().unwrap().clone()
    }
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
    Bus(child)
}

fn next(events: &Receiver<TrayEvent>) -> TrayEvent {
    events
        .recv_timeout(Duration::from_secs(5))
        .expect("a tray event")
}

type Layout = (i32, HashMap<String, OwnedValue>, Vec<OwnedValue>);

/// The id of each menu entry, and whether it is enabled, by its label;
/// submenus included.
async fn menu(conn: &zbus::Connection, item: &str) -> HashMap<String, (i32, bool)> {
    let reply = conn
        .call_method(
            Some(item),
            "/MenuBar",
            Some("com.canonical.dbusmenu"),
            "GetLayout",
            &(0_i32, -1_i32, Vec::<String>::new()),
        )
        .await
        .unwrap();
    let (_rev, root): (u32, Layout) = reply.body().deserialize().unwrap();
    let mut found = HashMap::new();
    let mut open = vec![root];
    while let Some((id, props, children)) = open.pop() {
        let prop = |name| props.get(name).cloned();
        if let Some(label) = prop("label").and_then(|v| String::try_from(v).ok()) {
            // Left out of the properties while it is the default, enabled.
            let enabled = prop("enabled").and_then(|v| bool::try_from(v).ok());
            found.insert(label, (id, enabled.unwrap_or(true)));
        }
        for child in children {
            open.push(Value::from(child).try_into().unwrap());
        }
    }
    found
}

fn pick(number: u8, label: &str) -> TrayEntry {
    TrayEntry {
        label: label.into(),
        enabled: true,
        kind: TrayEntryKind::Pick(number),
    }
}

async fn get(conn: &zbus::Connection, item: &str, name: &str) -> OwnedValue {
    let reply = conn
        .call_method(
            Some(item),
            "/StatusNotifierItem",
            Some("org.freedesktop.DBus.Properties"),
            "Get",
            &("org.kde.StatusNotifierItem", name),
        )
        .await
        .unwrap();
    reply.body().deserialize().unwrap()
}

async fn property(conn: &zbus::Connection, item: &str, name: &str) -> String {
    String::try_from(get(conn, item, name).await).unwrap()
}

/// The first icon's ARGB bytes.
async fn pixels(conn: &zbus::Connection, item: &str) -> Vec<u8> {
    let icons: Vec<(i32, i32, Vec<u8>)> = get(conn, item, "IconPixmap").await.try_into().unwrap();
    icons.into_iter().next().unwrap().2
}

#[test]
fn the_tray_registers_reports_clicks_and_follows_the_tray_host() {
    let _bus = private_bus();
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        let items = Arc::new(Mutex::new(Vec::new()));
        let watcher = zbus::connection::Builder::session()
            .unwrap()
            .serve_at(
                "/StatusNotifierWatcher",
                Watcher {
                    items: Arc::clone(&items),
                },
            )
            .unwrap()
            .name(WATCHER)
            .unwrap()
            .build()
            .await
            .unwrap();

        let (tx, events) = sync_channel(16);
        let state = TrayState {
            tooltip: "OwnCord".into(),
            entries: vec![
                pick(0, "Open"),
                TrayEntry {
                    label: "Status".into(),
                    enabled: true,
                    kind: TrayEntryKind::Menu(vec![pick(1, "Idle")]),
                },
                TrayEntry {
                    enabled: false,
                    ..pick(2, "Mute")
                },
                pick(3, "Quit"),
            ],
            ..TrayState::default()
        };
        let icon = TrayIcon {
            width: 1,
            height: 1,
            rgba: vec![0, 0, 0, 255],
        };
        let tray = LinuxTray::spawn(
            "com.owncord.native",
            "OwnCord",
            &icon,
            state.clone(),
            Arc::new(move |e| {
                let _ = tx.try_send(e);
            }),
        )
        .await
        .unwrap();

        let item = items.lock().unwrap().first().cloned().expect("registered");
        watcher
            .call_method(
                Some(item.as_str()),
                "/StatusNotifierItem",
                Some("org.kde.StatusNotifierItem"),
                "Activate",
                &(0_i32, 0_i32),
            )
            .await
            .unwrap();
        assert_eq!(next(&events), TrayEvent::Clicked);

        let entries = menu(&watcher, &item).await;
        for (label, number) in [("Quit", 3), ("Idle", 1)] {
            let (id, enabled) = entries[label];
            assert!(enabled, "{label}");
            watcher
                .call_method(
                    Some(item.as_str()),
                    "/MenuBar",
                    Some("com.canonical.dbusmenu"),
                    "Event",
                    &(id, "clicked", Value::from(0_i32), 0_u32),
                )
                .await
                .unwrap();
            assert_eq!(next(&events), TrayEvent::Picked(number), "{label}");
        }
        assert!(!entries["Mute"].1, "greyed out");

        // The unread dot and count replace the icon and set the label;
        // without them the starting icon shows again.
        assert_eq!(property(&watcher, &item, "XAyatanaLabel").await, "");
        let dotted = TrayState {
            icon: Some(TrayIcon {
                width: 1,
                height: 1,
                rgba: vec![208, 48, 47, 255],
            }),
            label: Some("3".into()),
            ..state.clone()
        };
        assert!(tray.update_later(dotted).await);
        assert_eq!(property(&watcher, &item, "XAyatanaLabel").await, "3");
        assert_eq!(pixels(&watcher, &item).await, [255, 208, 48, 47]);
        assert!(tray.update_later(state).await);
        assert_eq!(property(&watcher, &item, "XAyatanaLabel").await, "");
        assert_eq!(pixels(&watcher, &item).await, [255, 0, 0, 0]);

        watcher.release_name(WATCHER).await.unwrap();
        assert_eq!(next(&events), TrayEvent::Shown(false));
        watcher.request_name(WATCHER).await.unwrap();
        assert_eq!(next(&events), TrayEvent::Shown(true));
        drop(tray);
    });
}
