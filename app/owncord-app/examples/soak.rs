//! A long session in short: the same round of things a user does, over and
//! over, on the real app shell with a server in this process. Memory must stop
//! growing after the first rounds, and no view may stay alive.
//!
//! A round opens every channel, every Settings page, the emoji picker, the
//! search and the DM popup, types a line, and closes the window to the tray
//! and opens it again.
//!
//! Run: `cargo run --release -p owncord-app --features bench --example soak`
//! With `GPUI_LEAK_DETECTION=1` set for the build it also names what each
//! round left behind.
//!
//! Environment:
//! - `SOAK_ROUNDS` (default 8), `SOAK_CHANNELS` (default 40).
//! - `SOAK_SKIP=channels,settings,picker,search,dm,typing,tray`: parts to
//!   leave out.

#![allow(clippy::print_stdout, reason = "a measurement tool reports on stdout")]

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use gpui::{App, AsyncApp, Entity, Keystroke, px, size};
use owncord_app::desktop::{self, tray};
use owncord_app::process::metrics;
use owncord_app::{RunConfig, Started};
use owncord_bridge::spawn_tokio;
use owncord_client::ConnectParams;
use owncord_client::platform::{PlatformEvent, TrayCommand};
use owncord_client::types::{ChannelId, SecretString, SessionId};
use owncord_testserver::{FakeServer, MemConnector};
use owncord_viewmodel::{SettingsTab, ViewModels};

const TOKEN: &str = "soak-token";
const FIRST_CHANNEL: i64 = 1000;

fn env_u64(name: &str, default: u64) -> u64 {
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

async fn sleep(cx: &AsyncApp, ms: u64) {
    let timer = cx.background_executor().timer(Duration::from_millis(ms));
    timer.await;
}

fn keys(keys: &'static str, cx: &mut AsyncApp) {
    cx.update(|cx| {
        let Some(window) = cx.active_window().or_else(|| cx.windows().first().copied()) else {
            return;
        };
        for key in keys.split(' ') {
            if let Ok(key) = Keystroke::parse(key) {
                let _ = window.update(cx, |_, window, cx| window.dispatch_keystroke(key, cx));
            }
        }
    });
}

async fn sign_in(started: &Started, server: &FakeServer, cx: &mut AsyncApp) -> Option<SessionId> {
    server.add_account(TOKEN, 1, "owl");
    let params = ConnectParams::over_connector(
        "soak".to_owned(),
        Arc::new(MemConnector::new(server.clone())),
        server.history(),
        SecretString::from(TOKEN),
    );
    let client = started.client.clone();
    let connect = cx.update(|cx| spawn_tokio(cx, async move { client.connect(params).await }));
    let Ok(Ok(session)) = connect.await else {
        println!("ERROR the fake server did not take the sign-in");
        return None;
    };
    started.models.update(cx, |m, cx| {
        m.servers.update(cx, |s, cx| {
            s.signed_in("fake.local:443", "fake.local:443", session);
            s.set_user_name(session, "owl");
            cx.notify();
        });
        m.navigator.update(cx, |n, cx| {
            n.open_server(session);
            cx.notify();
        });
    });
    sleep(cx, 2000).await;
    Some(session)
}

fn open(models: &Entity<ViewModels>, session: SessionId, n: i64, cx: &mut AsyncApp) {
    cx.update(|cx| {
        let navigator = models.read(cx).navigator.clone();
        navigator.update(cx, |nav, cx| {
            if let Some(channel) = ChannelId::new(n) {
                nav.open_channel(session, channel);
            }
            cx.notify();
        });
    });
}

struct Soak {
    models: Entity<ViewModels>,
    session: SessionId,
    channels: i64,
    dm: i64,
    skip: Vec<String>,
}

impl Soak {
    fn does(&self, part: &str) -> bool {
        !self.skip.iter().any(|s| s == part)
    }

    async fn round(&self, cx: &mut AsyncApp) {
        if self.does("channels") {
            for n in 0..self.channels {
                open(&self.models, self.session, FIRST_CHANNEL + n, cx);
                sleep(cx, 60).await;
            }
        }
        open(&self.models, self.session, 1, cx);
        sleep(cx, 200).await;
        if self.does("typing") {
            keys("h e l l o", cx);
            sleep(cx, 100).await;
            keys("backspace backspace backspace backspace backspace", cx);
            sleep(cx, 100).await;
        }
        for (part, key) in [("picker", "ctrl-e"), ("search", "ctrl-f")] {
            if self.does(part) {
                keys(key, cx);
                sleep(cx, 400).await;
                keys("escape", cx);
                sleep(cx, 100).await;
                keys("escape", cx);
                sleep(cx, 200).await;
            }
        }
        if self.does("dm") {
            for open in [true, false] {
                cx.update(|cx: &mut App| {
                    let navigator = self.models.read(cx).navigator.clone();
                    navigator.update(cx, |n, cx| {
                        if let Some(dm) = ChannelId::new(self.dm) {
                            if open {
                                n.open_dm_popup(dm);
                            } else {
                                n.close_dm_tabs(&[dm]);
                            }
                        }
                        cx.notify();
                    });
                });
                sleep(cx, 300).await;
            }
        }
        if self.does("settings") {
            for tab in SettingsTab::ALL {
                cx.update(|cx| {
                    let navigator = self.models.read(cx).navigator.clone();
                    navigator.update(cx, |n, cx| {
                        n.open_settings(tab);
                        cx.notify();
                    });
                });
                sleep(cx, 120).await;
            }
            cx.update(|cx| {
                let navigator = self.models.read(cx).navigator.clone();
                navigator.update(cx, |n, cx| {
                    n.close_settings();
                    cx.notify();
                });
            });
            sleep(cx, 300).await;
        }
        if self.does("tray") {
            for window in cx.update(|cx| cx.windows()) {
                let _ = window.update(cx, |_, window, _| window.remove_window());
            }
            sleep(cx, 300).await;
            cx.update(|cx| {
                desktop::apply(PlatformEvent::Tray(TrayCommand::Open), &self.models, cx);
            });
            sleep(cx, 700).await;
        }
    }
}

/// What the leak detector says, counted by type.
fn left_behind(
    snapshot: &gpui::LeakDetectorSnapshot,
    cx: &mut AsyncApp,
) -> BTreeMap<String, usize> {
    let said = cx.update(|cx| {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            cx.assert_no_new_leaks(snapshot);
        }))
    });
    let mut out: BTreeMap<String, usize> = BTreeMap::new();
    let Err(panic) = said else {
        return out;
    };
    let text = panic.downcast_ref::<String>().cloned().unwrap_or_default();
    if std::env::var("LEAK_BACKTRACE").is_ok() {
        println!("{text}");
    }
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("Leaked handle for entity ") {
            let name = rest.split(" (").next().unwrap_or(rest);
            *out.entry(name.to_owned()).or_default() += 1;
        }
    }
    out
}

async fn run(started: Started, cx: &mut AsyncApp) {
    let server = FakeServer::new();
    let channels = i64::try_from(env_u64("SOAK_CHANNELS", 40)).unwrap_or(40);
    server.populate(channels, 500);
    for i in 0..200 {
        server.post_unheard(
            1,
            i % 3 + 1,
            &owncord_bench::message_text(i.unsigned_abs(), 5),
        );
    }
    for channel in 0..channels {
        for i in 0..100_i64 {
            let text = owncord_bench::message_text((channel * 100 + i).unsigned_abs(), 5);
            server.post_unheard(FIRST_CHANNEL + channel, i % 5 + 1, &text);
        }
    }
    let dm = server.add_dm(2, 0);
    for i in 0..60_i64 {
        server.post_unheard(dm, i % 2 + 1, &format!("Direct message {i}."));
    }
    let Some(session) = sign_in(&started, &server, cx).await else {
        return;
    };
    cx.update(tray::set_tray_present);
    let skip = std::env::var("SOAK_SKIP").unwrap_or_default();
    let soak = Soak {
        models: started.models.clone(),
        session,
        channels,
        dm,
        skip: skip.split(',').map(str::to_owned).collect(),
    };
    let rounds = env_u64("SOAK_ROUNDS", 8);
    let mut snapshot = cx.update(|cx| cx.leak_detector_snapshot());
    for round in 1..=rounds {
        soak.round(cx).await;
        sleep(cx, 1500).await;
        let memory = cx
            .background_executor()
            .spawn(async { owncord_bench::own_memory_mb() })
            .await;
        println!("SOAK round={round} own_mb={memory}");
        for (name, handles) in left_behind(&snapshot, cx) {
            println!("SOAK   new since the last round: {handles} x {name}");
        }
        snapshot = cx.update(|cx| cx.leak_detector_snapshot());
    }
    drop(server);
}

fn main() {
    metrics::mark_start();
    let config = RunConfig {
        window_size: size(px(1280.), px(800.)),
        on_started: Some(Box::new(move |started, cx| {
            cx.spawn(async move |cx: &mut AsyncApp| {
                run(started, cx).await;
                cx.update(|cx| cx.quit());
            })
            .detach();
        })),
        instance: None,
        ..RunConfig::default()
    };
    if let Err(e) = owncord_app::run(config) {
        println!("ERROR {e}");
    }
}
