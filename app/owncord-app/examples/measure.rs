//! Spike measurements B1, B2 and B7 (docs/history/spike-plan.md) on the real app
//! wiring, against an in-process fake server (no network, no sign-in
//! form): process start to the first drawn channel list (B1), frames drawn
//! while idle (B7), and a hold period for reading the resident memory from
//! outside (B2, and B3 with several servers).
//!
//! Environment:
//! - `MEASURE_SIZE=WxH`: window size (default 1280x800).
//! - `MEASURE_MODE=fake|fixture|connect|start`: a fake-server session
//!   (default), the sample session without a client session (screenshots), the
//!   sign-in screen, or a whole start (`measure/real_start.rs`).
//! - `MEASURE_SERVERS=N`: instead of one small server, N servers of 100
//!   channels and 500 members, all signed in, each one's `general` opened
//!   once and the first one shown again at the end (B3; 1 to 20).
//! - `MEASURE_CALL=1`: in fixture mode, the sample user is in a secured call
//!   in Lounge that started 12:41 ago (voice panel screenshots).
//! - `MEASURE_ROOMS=1`: in fixture mode, voice channels with people, timers
//!   and status lines.
//! - `MEASURE_TOUCH=1`: the sizes and the layout of a touch screen.
//! - `MEASURE_MANAGER=1`: in fixture mode, the user manages the channels.
//! - `MEASURE_RING=1`: in fixture mode, a DM call rings; `call` shows the DM
//!   with the call running, `out` with it ringing at the other person, and
//!   `popup` the ring in the DM popup.
//! - `MEASURE_VIDEO=1`: with `MEASURE_CALL`, five people are in that call,
//!   three with a camera and one with a shared screen, in the call view
//!   with moving test pictures; `MEASURE_VIDEO=grid|stage` also plays the
//!   shared screen, on the stage or not; `nine` has nine tiles, five
//!   cameras and four screens (B10); `off` has the own camera off and
//!   `none` all of them. The camera preview shows pictures
//!   too.
//!   With the `bench` feature it prints `VIDEO frames=.. draw p50=.. p99=..`
//!   and, on Linux, `VIDEO ui_thread_percent=..` of one core.
//! - `MEASURE_MUSIC=1`: with `MEASURE_VIDEO`, somebody shares music that two
//!   others hear; `own` has the user share too.
//! - `MEASURE_SETTINGS=Accessibility`: in fixture mode, open Settings on that
//!   tab (the names of `SettingsTab`; screenshots).
//! - `MEASURE_KEYS=1`: global keys as in a real run (X11 and Windows only).
//! - `MEASURE_PREFS=key=value,..`: settings to change first, by registry key,
//!   such as `appearance.large_font=true` (screenshots).
//! - `MEASURE_IDLE_SECS`: idle window for B7 after the caret stops (10).
//! - `MEASURE_HOLD_SECS`: stay open this long, then quit (0: stay open).
//!
//! Prints `B1 ms=..`, `B1c ms=..` (first frame), `B7 frames=.. secs=..` and `READY pid=..` lines.

#![allow(clippy::print_stdout, reason = "a measurement tool reports on stdout")]

#[path = "measure/real_start.rs"]
mod real_start;

use std::sync::Arc;
use std::time::Duration;

use gpui::{App, AsyncApp, Entity, px, size};
use owncord_app::process::metrics;
use owncord_app::{RunConfig, Started};
use owncord_bridge::spawn_tokio;
use owncord_client::test_support::FakePictures;
use owncord_client::types::{
    AnsweredCall, CallsView, CameraState, ChannelId, OutgoingCall, PeerTrust, PictureSize,
    RingPhase, SecretString, SessionId, SoundShareState, UserId, VideoKind, VideoSource,
    VoiceWatching,
};
use owncord_client::{ClientHandle, ConnectParams, SettingValue, SettingsStore};
use owncord_testserver::{FakeServer, MemConnector};
use owncord_viewmodel::{ConnectionBadge, SettingsTab, ViewModels, fixtures};

const TOKEN: &str = "measure-token";

fn env_u64(name: &str, default: u64) -> u64 {
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

fn window_size() -> gpui::Size<gpui::Pixels> {
    let raw = std::env::var("MEASURE_SIZE").unwrap_or_default();
    let mut parts = raw.split('x').map(|p| p.parse::<f32>().ok());
    match (parts.next().flatten(), parts.next().flatten()) {
        (Some(w), Some(h)) => size(px(w), px(h)),
        _ => size(px(1280.), px(800.)),
    }
}

fn fake_session(started: Started, cx: &mut App) {
    let server = FakeServer::new();
    server.add_account(TOKEN, 1, "owl");
    for i in 0..40 {
        let author = i % 3 + 1;
        server.post(1, author, &format!("Message {i} of the measurement run."));
    }
    let params = ConnectParams::over_connector(
        "measure".to_owned(),
        Arc::new(MemConnector::new(server.clone())),
        server.history(),
        SecretString::from(TOKEN),
    );
    let client = started.client.clone();
    let connect = spawn_tokio(cx, async move { client.connect(params).await });
    let models = started.models;
    let deltas = started.client.deltas();
    cx.spawn(async move |cx: &mut AsyncApp| {
        let session = match connect.await {
            Ok(Ok(session)) => session,
            other => {
                println!("ERROR connect failed: {other:?}");
                return;
            }
        };
        println!("CONNECTED ms={}", metrics::since_start().as_millis());
        cx.update(|cx| {
            let m = models.read(cx);
            let (servers, navigator) = (m.servers.clone(), m.navigator.clone());
            servers.update(cx, |s, cx| {
                s.signed_in("fake.local:443", "fake.local:443", session);
                s.set_user_name(session, "owl");
                cx.notify();
            });
            navigator.update(cx, |n, cx| {
                n.open_server(session);
                cx.notify();
            });
        });
        if std::env::var("MEASURE_DEBUG").is_ok() {
            for _ in 0..5 {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                cx.update(|cx| {
                    let m = models.read(cx);
                    println!(
                        "DEBUG pending={} groups={} route={:?} frames={} badge={:?}",
                        deltas.group_count(),
                        m.shown_tree().read(cx).groups().len(),
                        m.navigator.read(cx).main(),
                        metrics::frames(),
                        m.servers.read(cx).active().map(|e| e.badge)
                    );
                });
            }
        }
        // Keep the fake server alive for the run.
        std::future::pending::<()>().await;
        drop(server);
    })
    .detach();
}

/// The sample call with video, and test pictures at 30 a second.
fn video_call(started: &Started, session: SessionId, kind: &str, cx: &mut App) {
    let models = started.models.clone();
    let own = if kind == "off" || kind == "none" {
        CameraState::Off
    } else {
        CameraState::On
    };
    let (cameras, screens): (&[i64], &[i64]) = match kind {
        "none" => (&[], &[]),
        "nine" => (&[1, 2, 3, 4, 5], &[2, 3, 4, 5]),
        _ => (&[1, 2, 4], &[3]),
    };
    fixtures::lounge(&models, session, 5, cameras, screens, cx);
    fixtures::call_with_camera(&models, session, Duration::from_secs(12 * 60 + 41), own, cx);
    models.update(cx, |m, cx| m.open_call(cx));
    let source = |user, kind| UserId::new(user).map(|user| VideoSource { user, kind });
    let mut pictures = FakePictures::new(&started.client.video());
    let (hd, wide) = (
        PictureSize {
            width: 1280,
            height: 720,
        },
        PictureSize {
            width: 1920,
            height: 1080,
        },
    );
    let people: &[(i64, u8)] = if kind == "nine" {
        &[(1, 20), (2, 120), (3, 170), (4, 230), (5, 90)]
    } else {
        &[(1, 20), (2, 120), (4, 230)]
    };
    for &(user, hue) in people {
        if let Some(source) = source(user, VideoKind::Camera) {
            pictures.add(session, source, hd, hue);
        }
    }
    pictures.add_preview(hd, 60);
    let shown = if kind == "nine" { screens } else { &[3] };
    for screen in shown.iter().filter_map(|n| source(*n, VideoKind::Screen)) {
        pictures.add(session, screen, wide, 180);
        let grid = models.read(cx).call_grid.clone();
        grid.update(cx, |g, cx| {
            if matches!(kind, "grid" | "stage" | "nine") {
                g.play(screen, true);
            }
            if kind == "stage" {
                g.set_stage(Some(screen));
            }
            cx.notify();
        });
    }
    let executor = cx.background_executor().clone();
    cx.background_executor()
        .spawn(async move {
            loop {
                pictures.step();
                executor.timer(Duration::from_millis(33)).await;
            }
        })
        .detach();
    #[cfg(feature = "bench")]
    report_draws(cx);
}

/// The time to draw a frame while the pictures move, over ten seconds.
#[cfg(feature = "bench")]
fn report_draws(cx: &mut App) {
    let executor = cx.background_executor().clone();
    cx.spawn(async move |_: &mut AsyncApp| {
        executor.timer(Duration::from_secs(5)).await;
        gpui::set_trace_enabled(true);
        let mut collector = gpui::FrameTimingCollector::new();
        let mut draws = Vec::new();
        let (start, cpu) = (
            std::time::Instant::now(),
            owncord_bench::main_thread_ticks(),
        );
        for _ in 0..100 {
            executor.timer(Duration::from_millis(100)).await;
            for e in collector.collect_unseen() {
                if let gpui::FrameEvent::Draw(t) = e {
                    draws.push(t.draw_end.saturating_duration_since(t.draw_start));
                }
            }
        }
        gpui::set_trace_enabled(false);
        if let (Some(before), Some(now)) = (cpu, owncord_bench::main_thread_ticks()) {
            let whole = start.elapsed().as_millis().max(1);
            let busy = u128::from(now.saturating_sub(before)) * 10;
            println!("VIDEO ui_thread_percent={}", busy * 100 / whole);
        }
        draws.sort_unstable();
        let at = |share: usize| draws.get(draws.len() * share / 100).copied();
        println!(
            "VIDEO frames={} draw p50={:?} p99={:?}",
            draws.len(),
            at(50).unwrap_or_default(),
            at(99).unwrap_or_default()
        );
    })
    .detach();
}

/// Changes the settings in `MEASURE_PREFS` (nothing is saved to disk).
fn set_prefs(store: &SettingsStore) {
    let raw = std::env::var("MEASURE_PREFS").unwrap_or_default();
    for (key, value) in raw.split(',').filter_map(|p| p.split_once('=')) {
        let value = match (value.parse(), value.parse()) {
            (Ok(on), _) => SettingValue::Bool(on),
            (_, Ok(n)) => SettingValue::Int(n),
            _ => SettingValue::Text(Arc::from(value)),
        };
        if let Err(e) = store.set(key, value) {
            println!("ERROR {key}: {e}");
        }
    }
}

/// `count` populated servers, signed in one after the other. Each opens
/// `general` (100 messages) once, as a user looking around does, so what a
/// server left behind still holds is in the number. The fake servers live in
/// this process, so their own memory is counted too.
fn several_servers(started: Started, count: u64, cx: &mut App) {
    let client = started.client.clone();
    let models = started.models;
    cx.spawn(async move |cx: &mut AsyncApp| {
        let mut servers = Vec::new();
        let mut sessions = Vec::new();
        for n in 1..=count {
            let server = FakeServer::new();
            server.add_account(TOKEN, 1, "owl");
            server.populate(100, 500);
            for i in 0..100 {
                server.post(1, i % 3 + 1, &format!("Message {i} on server {n}."));
            }
            let Some(session) = join(&client, &server, n, cx).await else {
                return;
            };
            servers.push(server);
            sessions.push(session);
            let key = format!("fake{n}.local:443");
            cx.update(|cx| {
                let m = models.read(cx);
                let (list, navigator) = (m.servers.clone(), m.navigator.clone());
                list.update(cx, |s, cx| {
                    s.signed_in(&key, &key, session);
                    s.set_user_name(session, "owl");
                    cx.notify();
                });
                navigator.update(cx, |n, cx| {
                    n.open_server(session);
                    cx.notify();
                });
            });
            // `ready` first, then the channel, then its history.
            cx.background_executor().timer(Duration::from_secs(1)).await;
            cx.update(|cx| {
                let navigator = models.read(cx).navigator.clone();
                navigator.update(cx, |n, cx| {
                    if let Some(general) = ChannelId::new(1) {
                        n.open_channel(session, general);
                    }
                    cx.notify();
                });
            });
            cx.background_executor().timer(Duration::from_secs(1)).await;
        }
        cx.update(|cx| {
            let m = models.read(cx);
            let (list, navigator) = (m.servers.clone(), m.navigator.clone());
            if let Some(first) = sessions.first().copied() {
                list.update(cx, |s, cx| {
                    s.activate(first);
                    cx.notify();
                });
                navigator.update(cx, |n, cx| {
                    n.open_server(first);
                    cx.notify();
                });
            }
        });
        cx.background_executor().timer(Duration::from_secs(1)).await;
        cx.update(|cx| {
            let m = models.read(cx);
            let live = m
                .servers
                .read(cx)
                .entries()
                .iter()
                .filter(|e| e.badge == ConnectionBadge::Connected)
                .count();
            println!("SERVERS live={live}");
        });
        // Keep the fake servers alive for the run.
        std::future::pending::<()>().await;
        drop(servers);
    })
    .detach();
}

/// Signs in on `server`; prints the error and gives `None` when it fails.
async fn join(
    client: &ClientHandle,
    server: &FakeServer,
    n: u64,
    cx: &mut AsyncApp,
) -> Option<SessionId> {
    let params = ConnectParams::over_connector(
        format!("measure-{n}"),
        Arc::new(MemConnector::new(server.clone())),
        server.history(),
        SecretString::from(TOKEN),
    );
    let client = client.clone();
    let connect = cx.update(|cx| spawn_tokio(cx, async move { client.connect(params).await }));
    match connect.await {
        Ok(Ok(session)) => Some(session),
        other => {
            println!("ERROR connect failed: {other:?}");
            None
        }
    }
}

/// The music `MEASURE_MUSIC` asks for.
fn music(models: &Entity<ViewModels>, own: bool, cx: &mut App) {
    let own = if own {
        SoundShareState::On
    } else {
        SoundShareState::Off
    };
    let hears = |who: i64, whose: i64| {
        Some(VoiceWatching {
            user_id: UserId::new(who)?,
            user_ids: Vec::new(),
            music_id: UserId::new(whose),
        })
    };
    let others: Vec<_> = [hears(2, 5), hears(4, 5)].into_iter().flatten().collect();
    fixtures::music(models, own, &[5], &others, cx);
}

/// The DM call `MEASURE_RING` asks for.
fn ring(models: &Entity<ViewModels>, cx: &mut App) {
    let Some(session) = owncord_client::types::SessionId::new(1) else {
        return;
    };
    let dms = vec![fixtures::dm(
        100,
        "Mira Okonkwo",
        2,
        "want to talk about tonight?",
    )];
    fixtures::set_dms(models, session, dms, cx);
    let now = cx.background_executor().now();
    let until = now + Duration::from_secs(30);
    let (Some(dm), Some(peer)) = (ChannelId::new(100), UserId::new(2)) else {
        return;
    };
    let elapsed = Duration::from_secs(12 * 60 + 41);
    let (calls, people): (CallsView, &[i64]) = match std::env::var("MEASURE_RING").as_deref() {
        Ok("call") => (
            CallsView {
                answered: Some(AnsweredCall {
                    channel: dm,
                    since: now.checked_sub(elapsed).unwrap_or(now),
                    alone: false,
                }),
                ..CallsView::default()
            },
            &[2, 1],
        ),
        Ok("out") => (
            CallsView {
                outgoing: Some(OutgoingCall {
                    channel: dm,
                    phase: RingPhase::Ringing { until },
                    pending: [peer].into(),
                }),
                ..CallsView::default()
            },
            &[1],
        ),
        shown => {
            fixtures::set_ring(models, session, Some((100, 2, until)), cx);
            if shown == Ok("popup") {
                let navigator = models.read(cx).navigator.clone();
                navigator.update(cx, |n, cx| {
                    n.open_dm_popup(dm);
                    cx.notify();
                });
            }
            return;
        }
    };
    fixtures::set_voice(models, session, 100, people, cx);
    fixtures::call_in(models, session, 100, elapsed, cx);
    fixtures::set_calls(models, session, calls, cx);
    let navigator = models.read(cx).navigator.clone();
    navigator.update(cx, |n, cx| {
        n.open_channel(session, dm);
        cx.notify();
    });
}

/// Opens the Settings tab that `MEASURE_SETTINGS` names.
fn open_settings(started: &Started, cx: &mut App) {
    let Ok(name) = std::env::var("MEASURE_SETTINGS") else {
        return;
    };
    let tab = SettingsTab::ALL
        .into_iter()
        .find(|t| format!("{t:?}") == name);
    let Some(tab) = tab else {
        println!("ERROR no settings tab {name}");
        return;
    };
    let navigator = started.models.read(cx).navigator.clone();
    navigator.update(cx, |n, cx| {
        n.open_settings(tab);
        cx.notify();
    });
}

fn report(cx: &mut App) {
    let idle = Duration::from_secs(env_u64("MEASURE_IDLE_SECS", 10));
    let hold = env_u64("MEASURE_HOLD_SECS", 0);
    let executor = cx.background_executor().clone();
    cx.spawn(async move |cx: &mut AsyncApp| {
        // Wait for the channel list (B1), at most 60 s.
        for _ in 0..600 {
            if metrics::first_channel_list().is_some() {
                break;
            }
            executor.timer(Duration::from_millis(100)).await;
        }
        match metrics::first_channel_list() {
            Some(d) => println!("B1 ms={}", d.as_millis()),
            None => println!("B1 none"),
        }
        if let Some(d) = metrics::first_frame() {
            println!("B1c ms={}", d.as_millis());
        }
        // The caret blinks for 30 s after the last input, then stops. With
        // MEASURE_SERVERS each server opens a channel first, about 2 s each.
        let opening = 3 * env_u64("MEASURE_SERVERS", 0);
        executor.timer(Duration::from_secs(32 + opening)).await;
        let before = metrics::frames();
        executor.timer(idle).await;
        println!(
            "B7 frames={} secs={}",
            metrics::frames() - before,
            idle.as_secs()
        );
        println!("READY pid={}", std::process::id());
        if hold > 0 {
            executor.timer(Duration::from_secs(hold)).await;
            println!("B7-hold frames_total={}", metrics::frames());
            cx.update(|cx| cx.quit());
        }
    })
    .detach();
}

fn main() {
    let mode = std::env::var("MEASURE_MODE").unwrap_or_else(|_| "fake".to_owned());
    if mode == "start" {
        if let Err(e) = real_start::run() {
            println!("ERROR {e}");
        }
        return;
    }
    metrics::mark_start();
    let _log = owncord_app::process::logging::init(
        &owncord_app::process::logging::LogSettings::from_env(),
        None,
    );
    let config = RunConfig {
        window_size: window_size(),
        on_started: Some(Box::new(move |started, cx| {
            set_prefs(&started.client.settings());
            if std::env::var("MEASURE_TOUCH").is_ok() {
                owncord_ui::Theme::set_touch(true, cx);
            }
            if std::env::var("MEASURE_KEYS").is_ok() {
                owncord_app::voice::shortcuts::system::start_global(cx).detach();
            }
            match mode.as_str() {
                "fixture" => {
                    if let Some(session) = SessionId::new(1) {
                        fixtures::load(&started.models, session, 40, cx);
                        if std::env::var("MEASURE_ROOMS").is_ok() {
                            fixtures::set_rooms(&started.models, session, 12 * 60 + 41, cx);
                        }
                        if std::env::var("MEASURE_MANAGER").is_ok() {
                            fixtures::manage_channels(&started.models, session, cx);
                        }
                        let call = std::env::var("MEASURE_CALL").is_ok();
                        if let Some(kind) = std::env::var("MEASURE_VIDEO").ok().filter(|_| call) {
                            video_call(&started, session, &kind, cx);
                        } else if call {
                            fixtures::call(
                                &started.models,
                                session,
                                Duration::from_secs(12 * 60 + 41),
                                cx,
                            );
                            // Two minutes with one spike.
                            let pings: Vec<u32> = (0..60)
                                .map(|n| match n {
                                    26..=30 => 24 + (5 - 28_u32.abs_diff(n)) * 5,
                                    n => 22 + n * 7 % 5,
                                })
                                .collect();
                            fixtures::measure(&started.models, &pings, cx);
                            let new = "5C10 E8F7 2B9D 6630 91AC 04BE D7F2 8A15";
                            let peers = [
                                (
                                    2,
                                    PeerTrust::Verified,
                                    Some("A3F2 91BC 07DE 44A1 66D0 3C8B 19F4 E052"),
                                ),
                                (3, PeerTrust::NewDevice, Some(new)),
                            ];
                            fixtures::identities(&started.models, &peers, cx);
                        }
                    }
                    if let Ok(own) = std::env::var("MEASURE_MUSIC") {
                        music(&started.models, own == "own", cx);
                    }
                    if std::env::var("MEASURE_RING").is_ok() {
                        ring(&started.models, cx);
                    }
                    open_settings(&started, cx);
                }
                "connect" => {}
                _ => match env_u64("MEASURE_SERVERS", 0) {
                    0 => fake_session(started, cx),
                    n => several_servers(started, n.min(20), cx),
                },
            }
            report(cx);
        })),
        instance: None,
        ..RunConfig::default()
    };
    if let Err(e) = owncord_app::run(config) {
        println!("ERROR {e}");
    }
}
