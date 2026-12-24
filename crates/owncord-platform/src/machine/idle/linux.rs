//! Linux: the idle time asked of the desktop over the session bus, then of
//! the Wayland compositor.
//!
//! After J3vb/OwnCord (AGPL-3.0)
//! `Client/src-tauri/src/idle.rs`.

use std::time::Duration;

mod wayland;

/// Longest wait for one D-Bus answer.
const CALL_TIMEOUT: Duration = Duration::from_millis(500);

pub(super) async fn platform_idle() -> Option<Duration> {
    match from_the_bus().await {
        Some(idle) => Some(idle),
        None => tokio::task::spawn_blocking(wayland::idle).await.ok()?,
    }
}

async fn from_the_bus() -> Option<Duration> {
    let conn = tokio::time::timeout(CALL_TIMEOUT, zbus::Connection::session())
        .await
        .ok()?
        .ok()?;
    let mutter = call_ms(
        &conn,
        "org.gnome.Mutter.IdleMonitor",
        "/org/gnome/Mutter/IdleMonitor/Core",
        "org.gnome.Mutter.IdleMonitor",
        "GetIdletime",
    )
    .await;
    let ms = match mutter {
        Some(ms) => Some(ms),
        None => {
            call_ms(
                &conn,
                "org.freedesktop.ScreenSaver",
                "/org/freedesktop/ScreenSaver",
                "org.freedesktop.ScreenSaver",
                "GetSessionIdleTime",
            )
            .await
        }
    };
    ms.map(Duration::from_millis)
}

/// One method call answering a millisecond count (`t` from Mutter, `u`
/// from the ScreenSaver interface).
async fn call_ms(
    conn: &zbus::Connection,
    service: &str,
    path: &str,
    interface: &str,
    method: &str,
) -> Option<u64> {
    let call = conn.call_method(Some(service), path, Some(interface), method, &());
    let reply = tokio::time::timeout(CALL_TIMEOUT, call).await.ok()?.ok()?;
    let body = reply.body();
    body.deserialize::<u64>()
        .ok()
        .or_else(|| body.deserialize::<u32>().ok().map(u64::from))
}
