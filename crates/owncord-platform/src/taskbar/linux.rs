//! The launcher count as a Unity `LauncherEntry.Update` signal on the
//! session bus, which KDE Plasma, Ubuntu's dock and Dash to Dock read.
//! Copied in part from J3vb/OwnCord `Client/src-tauri/src/unread_badge.rs`
//! (AGPL-3.0).

use std::collections::HashMap;
use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use zbus::zvariant::Value;

/// Sends the launcher count. The bus connection is kept for the app's
/// lifetime: a dock drops the count once its sender leaves the bus.
#[derive(Debug, Clone)]
pub struct LauncherCount {
    uri: Arc<str>,
    latest: Arc<AtomicU32>,
    bus: Arc<tokio::sync::Mutex<Option<zbus::Connection>>>,
}

impl LauncherCount {
    /// For the launcher entry of `<app_id>.desktop`. Connects on first use.
    pub fn new(app_id: &str) -> Self {
        Self {
            uri: format!("application://{app_id}.desktop").into(),
            latest: Arc::new(AtomicU32::new(0)),
            bus: Arc::new(tokio::sync::Mutex::new(None)),
        }
    }

    /// Records `count` as the newest and returns the work that sends the
    /// newest recorded count (so two sends that run out of order still end
    /// on the newer one). Run it on any executor; it never panics. Its
    /// result is `false` when no session bus took the signal (logged).
    pub fn set_later(&self, count: u32) -> impl Future<Output = bool> + Send + 'static {
        self.latest.store(count, Ordering::SeqCst);
        let this = self.clone();
        async move {
            let mut bus = this.bus.lock().await;
            if bus.is_none() {
                match zbus::Connection::session().await {
                    Ok(conn) => *bus = Some(conn),
                    Err(e) => {
                        tracing::debug!(error = %e, "no session bus for the launcher count");
                        return false;
                    }
                }
            }
            let Some(conn) = bus.as_ref() else {
                return false;
            };
            let count = this.latest.load(Ordering::SeqCst);
            let props = HashMap::from([
                ("count", Value::from(i64::from(count))),
                ("count-visible", Value::from(count > 0)),
            ]);
            let sent = conn
                .emit_signal(
                    None::<zbus::names::BusName<'_>>,
                    "/",
                    "com.canonical.Unity.LauncherEntry",
                    "Update",
                    &(&*this.uri, props),
                )
                .await;
            if let Err(e) = sent {
                tracing::debug!(error = %e, "the launcher count was not sent");
                *bus = None;
                return false;
            }
            true
        }
    }
}
