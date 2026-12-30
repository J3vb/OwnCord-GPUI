//! Linux: asked of the desktop over the session bus, and of the X server.
//! Both give up a hold by themselves when its connection ends, so also when
//! the app crashes.

use std::collections::HashMap;
use std::time::Duration;

use tokio::sync::oneshot;
use x11rb::connection::Connection as _;
use x11rb::protocol::screensaver::ConnectionExt as _;
use x11rb::rust_connection::RustConnection;
use zbus::Connection;
use zbus::zvariant::{OwnedObjectPath, Value};

/// The longest wait for an answer: the portal may have to start first.
const CALL_TIMEOUT: Duration = Duration::from_secs(5);

const SAVER: (&str, &str) = (
    "org.freedesktop.ScreenSaver",
    "/org/freedesktop/ScreenSaver",
);
const PORTAL: (&str, &str) = (
    "org.freedesktop.portal.Desktop",
    "/org/freedesktop/portal/desktop",
);

/// The portal's flag for "the session counts as in use".
const IDLE: u32 = 8;

/// Holds the display on; its end is told to a task that gives both back.
#[derive(Debug)]
pub(super) struct Hold {
    _end: oneshot::Sender<()>,
}

pub(super) async fn ask(app: &str, reason: &str) -> Option<Hold> {
    let x = tokio::task::spawn_blocking(suspend_x11)
        .await
        .ok()
        .flatten();
    let bus = in_time(Connection::session()).await;
    hold(bus, x, app, reason).await
}

async fn hold(
    bus: Option<Connection>,
    x: Option<RustConnection>,
    app: &str,
    reason: &str,
) -> Option<Hold> {
    let given = match &bus {
        Some(bus) => inhibit(bus, app, reason).await,
        None => None,
    };
    if x.is_none() && given.is_none() {
        tracing::info!(target: "owncord_platform", "no desktop keeps the display on");
        return None;
    }
    let (_end, ended) = oneshot::channel::<()>();
    // detached: ends with the hold; without it the desktop frees the display
    // when this process ends.
    tokio::spawn(async move {
        let _ = ended.await;
        drop(x);
        if let Some((bus, given)) = bus.zip(given) {
            give_back(&bus, given).await;
        }
    });
    Some(Hold { _end })
}

/// What a desktop gave for the hold.
#[derive(Debug, PartialEq, Eq)]
enum Given {
    /// Its number at the screen saver.
    Cookie(u32),
    /// The portal's request.
    Request(OwnedObjectPath),
}

async fn in_time<T, E>(call: impl Future<Output = Result<T, E>>) -> Option<T> {
    tokio::time::timeout(CALL_TIMEOUT, call).await.ok()?.ok()
}

async fn inhibit(bus: &Connection, app: &str, reason: &str) -> Option<Given> {
    let (name, path) = SAVER;
    let args = (app, reason);
    let call = bus.call_method(Some(name), path, Some(name), "Inhibit", &args);
    if let Some(reply) = in_time(call).await
        && let Ok(cookie) = reply.body().deserialize()
    {
        return Some(Given::Cookie(cookie));
    }
    let (name, path) = PORTAL;
    let options = HashMap::from([("reason", Value::from(reason))]);
    let args = ("", IDLE, options);
    let interface = Some("org.freedesktop.portal.Inhibit");
    let call = bus.call_method(Some(name), path, interface, "Inhibit", &args);
    let request = in_time(call).await?.body().deserialize().ok()?;
    Some(Given::Request(request))
}

async fn give_back(bus: &Connection, given: Given) {
    match given {
        Given::Cookie(cookie) => {
            let (name, path) = SAVER;
            in_time(bus.call_method(Some(name), path, Some(name), "UnInhibit", &cookie)).await;
        }
        Given::Request(request) => {
            let interface = Some("org.freedesktop.portal.Request");
            in_time(bus.call_method(Some(PORTAL.0), &request, interface, "Close", &())).await;
        }
    }
}

/// Holds the timer that turns the display off by itself, which not every
/// desktop on X11 looks after. `None` on Wayland and without a server. Blocks.
fn suspend_x11() -> Option<RustConnection> {
    if crate::screen::desktop_picks(false).is_some() {
        return None;
    }
    let (x, _) = x11rb::connect(None).ok()?;
    x.screensaver_query_version(1, 1).ok()?.reply().ok()?;
    x.screensaver_suspend(1).ok()?.check().ok()?;
    x.flush().ok()?;
    Some(x)
}

#[cfg(test)]
#[expect(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]
mod tests {
    use std::sync::{Arc, Mutex};

    use zbus::zvariant::OwnedValue;

    use super::*;

    type Log = Arc<Mutex<Vec<String>>>;

    struct Saver(Log);

    #[zbus::interface(name = "org.freedesktop.ScreenSaver")]
    impl Saver {
        fn inhibit(&self, app: String, reason: String) -> u32 {
            self.0.lock().unwrap().push(format!("{app}: {reason}"));
            42
        }

        #[zbus(name = "UnInhibit")]
        fn un_inhibit(&self, cookie: u32) {
            self.0.lock().unwrap().push(format!("over: {cookie}"));
        }
    }

    struct Portal(Log);

    #[zbus::interface(name = "org.freedesktop.portal.Inhibit")]
    impl Portal {
        fn inhibit(
            &self,
            _window: String,
            flags: u32,
            options: HashMap<String, OwnedValue>,
        ) -> OwnedObjectPath {
            let reason: &str = options["reason"].downcast_ref().unwrap();
            self.0.lock().unwrap().push(format!("{flags}: {reason}"));
            OwnedObjectPath::try_from("/request/1").unwrap()
        }
    }

    struct Request(Log);

    #[zbus::interface(name = "org.freedesktop.portal.Request")]
    impl Request {
        fn close(&self) {
            self.0.lock().unwrap().push("closed".into());
        }
    }

    /// A desktop at the other end of a private connection.
    async fn desktop(saver: bool) -> (Connection, Connection, Log) {
        let log = Log::default();
        let (a, b) = std::os::unix::net::UnixStream::pair().unwrap();
        let mut server = zbus::connection::Builder::async_io_unix_stream(a)
            .server(zbus::Guid::generate())
            .unwrap()
            .p2p()
            .serve_at(PORTAL.1, Portal(log.clone()))
            .unwrap()
            .serve_at("/request/1", Request(log.clone()))
            .unwrap();
        if saver {
            server = server.serve_at(SAVER.1, Saver(log.clone())).unwrap();
        }
        let client = zbus::connection::Builder::async_io_unix_stream(b)
            .p2p()
            .build();
        let (server, client) = tokio::join!(server.build(), client);
        (server.unwrap(), client.unwrap(), log)
    }

    /// Waits in real time: the bus runs on its own executor.
    async fn until(log: &Log, lines: &[&str]) {
        for _ in 0..200 {
            if *log.lock().unwrap() == lines {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("{:?}", log.lock().unwrap());
    }

    #[tokio::test]
    async fn the_desktop_is_asked_and_told_when_it_is_over() {
        let (_server, client, log) = desktop(true).await;
        let hold = hold(Some(client), None, "OwnCord", "A video").await;
        until(&log, &["OwnCord: A video"]).await;
        drop(hold.unwrap());
        until(&log, &["OwnCord: A video", "over: 42"]).await;
    }

    #[tokio::test]
    async fn without_a_screen_saver_the_portal_is_asked() {
        let (_server, client, log) = desktop(false).await;
        let hold = hold(Some(client), None, "OwnCord", "A video").await;
        until(&log, &["8: A video"]).await;
        drop(hold.unwrap());
        until(&log, &["8: A video", "closed"]).await;
    }

    #[tokio::test]
    async fn without_a_desktop_nothing_is_held() {
        assert!(hold(None, None, "OwnCord", "A video").await.is_none());
    }
}
