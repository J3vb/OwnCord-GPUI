//! The Linux launcher count against a private session bus: the signal a
//! dock reads carries the newest count, and 0 hides it. One test per file:
//! it points this process at its own bus.

#![cfg(target_os = "linux")]
#![expect(
    clippy::disallowed_methods,
    reason = "G-070: a test drives the runtime from its thread; tests only"
)]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

use std::collections::HashMap;
use std::io::{BufRead as _, BufReader};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use futures_util::StreamExt as _;
use owncord_platform::taskbar::LauncherCount;
use zbus::zvariant::OwnedValue;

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

type Update = (String, HashMap<String, OwnedValue>);

async fn next(stream: &mut zbus::MessageStream) -> (String, i64, bool) {
    let msg = tokio::time::timeout(Duration::from_secs(5), stream.next())
        .await
        .expect("a launcher signal")
        .unwrap()
        .unwrap();
    let (uri, props): Update = msg.body().deserialize().unwrap();
    let count = i64::try_from(props["count"].clone()).unwrap();
    let visible = bool::try_from(props["count-visible"].clone()).unwrap();
    (uri, count, visible)
}

#[test]
fn the_launcher_count_reaches_the_dock_and_ends_on_the_newest() {
    let _bus = private_bus();
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        let dock = zbus::Connection::session().await.unwrap();
        let rule = zbus::MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .interface("com.canonical.Unity.LauncherEntry")
            .unwrap()
            .member("Update")
            .unwrap()
            .build();
        let mut stream = zbus::MessageStream::for_match_rule(rule, &dock, None)
            .await
            .unwrap();

        let launcher = LauncherCount::new("com.owncord.native");
        assert!(launcher.set_later(5).await);
        assert_eq!(
            next(&mut stream).await,
            ("application://com.owncord.native.desktop".into(), 5, true)
        );

        // Two sends that run out of order both carry the newer count.
        let older = launcher.set_later(7);
        let newer = launcher.set_later(0);
        assert!(newer.await);
        assert!(older.await);
        assert_eq!(next(&mut stream).await.1, 0);
        let (_, count, visible) = next(&mut stream).await;
        assert_eq!((count, visible), (0, false));
    });
}
