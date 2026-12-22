//! The Linux tray started before any tray host: the icon says it is not
//! shown, and registers when a host appears. One test per file: it points
//! this process at its own bus.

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

use std::io::{BufRead as _, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::sync_channel;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use owncord_platform::tray::{LinuxTray, TrayEvent, TrayIcon, TrayState};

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

#[test]
fn a_tray_host_that_starts_later_gets_the_icon() {
    let _bus = private_bus();
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        let (tx, events) = sync_channel(16);
        let icon = TrayIcon {
            width: 1,
            height: 1,
            rgba: vec![0, 0, 0, 255],
        };
        let _tray = LinuxTray::spawn(
            "com.owncord.native",
            "OwnCord",
            &icon,
            TrayState::default(),
            Arc::new(move |e| {
                let _ = tx.try_send(e);
            }),
        )
        .await
        .unwrap();
        let next = || events.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(next(), TrayEvent::Shown(false));

        let items = Arc::new(Mutex::new(Vec::new()));
        let _watcher = zbus::connection::Builder::session()
            .unwrap()
            .serve_at(
                "/StatusNotifierWatcher",
                Watcher {
                    items: Arc::clone(&items),
                },
            )
            .unwrap()
            .name("org.kde.StatusNotifierWatcher")
            .unwrap()
            .build()
            .await
            .unwrap();
        assert_eq!(next(), TrayEvent::Shown(true));
        for _ in 0..500 {
            if !items.lock().unwrap().is_empty() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("the icon did not register");
    });
}
