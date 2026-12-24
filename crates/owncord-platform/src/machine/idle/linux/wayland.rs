//! The idle time a Wayland compositor gives with `ext-idle-notify-v1`, for
//! the desktops without GNOME's or X11's source: KDE Plasma on Wayland and
//! those built on wlroots.
//!
//! The protocol tells of changes and has no clock: `idled` once nothing was
//! typed for the asked time, `resumed` on the next input. One thread holds the
//! connection and keeps when the quiet began.
//!
//! After J3vb/OwnCord (AGPL-3.0) `Client/src-tauri/src/idle_wayland.rs`.

use std::os::fd::AsRawFd as _;
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::{Duration, Instant};

use wayland_client::backend::WaylandError;
use wayland_client::globals::{GlobalList, GlobalListContents, registry_queue_init};
use wayland_client::protocol::{wl_registry, wl_seat};
use wayland_client::{Connection, Dispatch, EventQueue, Proxy as _, QueueHandle, delegate_noop};
use wayland_protocols::ext::idle_notify::v1::client::{
    ext_idle_notification_v1::{self, ExtIdleNotificationV1},
    ext_idle_notifier_v1::ExtIdleNotifierV1,
};

/// How long nothing is typed before the compositor says `idled`.
const THRESHOLD: Duration = Duration::from_secs(1);
/// `poll(2)`: wait until there is something to read.
const FOREVER: i32 = -1;

/// When the quiet began; `None` while there is input.
type Quiet = Mutex<Option<Instant>>;

/// The one watch of this process. Its thread holds the other end, so a watch
/// whose connection broke is gone here too and the next question starts anew.
static WATCH: Mutex<Weak<Quiet>> = Mutex::new(Weak::new());

/// How long nothing was typed, or `None` off Wayland, where the compositor
/// lacks the protocol, and without a seat. Blocks while it connects.
pub(super) fn idle() -> Option<Duration> {
    std::env::var_os("WAYLAND_DISPLAY")?;
    let mut watch = WATCH.lock().unwrap_or_else(PoisonError::into_inner);
    let quiet = match watch.upgrade() {
        Some(quiet) => quiet,
        None => {
            let quiet = start()?;
            *watch = Arc::downgrade(&quiet);
            quiet
        }
    };
    let since = *quiet.lock().unwrap_or_else(PoisonError::into_inner);
    Some(length(since, Instant::now()))
}

fn length(since: Option<Instant>, now: Instant) -> Duration {
    since.map_or(Duration::ZERO, |since| now.saturating_duration_since(since))
}

/// `idled` comes one threshold after the last input.
fn began(idled: Instant) -> Instant {
    idled.checked_sub(THRESHOLD).unwrap_or(idled)
}

struct State(Arc<Quiet>);

impl Dispatch<ExtIdleNotificationV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &ExtIdleNotificationV1,
        event: ext_idle_notification_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let since = match event {
            ext_idle_notification_v1::Event::Idled => Some(began(Instant::now())),
            ext_idle_notification_v1::Event::Resumed => None,
            _ => return,
        };
        *state.0.lock().unwrap_or_else(PoisonError::into_inner) = since;
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

delegate_noop!(State: ignore wl_seat::WlSeat);
delegate_noop!(State: ignore ExtIdleNotifierV1);

/// Connects, asks to be told, and leaves a thread that listens.
fn start() -> Option<Arc<Quiet>> {
    let connection = Connection::connect_to_env().ok()?;
    let (globals, mut queue) = registry_queue_init::<State>(&connection).ok()?;
    let asked = ask(&globals, &queue.handle())?;
    let quiet = Arc::new(Quiet::default());
    let mut state = State(Arc::clone(&quiet));
    queue.roundtrip(&mut state).ok()?;
    std::thread::Builder::new()
        .name("wayland-idle".to_owned())
        .spawn(move || {
            let _asked = asked;
            if let Err(e) = listen(&connection, &mut queue, &mut state) {
                tracing::debug!(error = %e, "the compositor no longer tells the idle time");
            }
        })
        .ok()?;
    Some(quiet)
}

fn ask(
    globals: &GlobalList,
    handle: &QueueHandle<State>,
) -> Option<(ExtIdleNotificationV1, ExtIdleNotifierV1)> {
    let seat: wl_seat::WlSeat = globals.bind(handle, 1..=1, ()).ok()?;
    let notifier: ExtIdleNotifierV1 = globals.bind(handle, 1..=2, ()).ok()?;
    let after = u32::try_from(THRESHOLD.as_millis()).unwrap_or(u32::MAX);
    // Version 2 counts input alone. Version 1 also takes a playing video for
    // somebody at the keyboard, which is the best it can say.
    let notification = if notifier.version() >= 2 {
        notifier.get_input_idle_notification(after, &seat, handle, ())
    } else {
        notifier.get_idle_notification(after, &seat, handle, ())
    };
    Some((notification, notifier))
}

/// Until the connection breaks.
fn listen(
    connection: &Connection,
    queue: &mut EventQueue<State>,
    state: &mut State,
) -> Result<(), Box<dyn std::error::Error>> {
    loop {
        queue.dispatch_pending(state)?;
        connection.flush()?;
        let Some(guard) = queue.prepare_read() else {
            continue;
        };
        let mut wait = libc::pollfd {
            fd: guard.connection_fd().as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: `wait` is one live pollfd and the count says so.
        let ready = unsafe { libc::poll(&raw mut wait, 1, FOREVER) };
        if ready > 0 {
            match guard.read() {
                Err(WaylandError::Io(e)) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                read => {
                    read?;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_quiet_counts_from_the_last_input() {
        let now = Instant::now();
        assert_eq!(length(None, now), Duration::ZERO);
        assert_eq!(length(Some(began(now)), now), THRESHOLD);
        let later = now + Duration::from_secs(90);
        assert_eq!(length(Some(now), later), Duration::from_secs(90));
        assert_eq!(length(Some(later), now), Duration::ZERO, "clocks apart");
    }
}
