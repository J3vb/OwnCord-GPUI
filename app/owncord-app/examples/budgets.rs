//! Budgets B4, B6, B11 and B13 (docs/architecture/01-goals.md section 1) on the real
//! app shell. One of them per run, as `BUDGET` says:
//!
//! - `pictures` (B4): a channel of 10,000 messages, every tenth a picture, is
//!   scrolled from the newest to the oldest and left again. Memory before,
//!   at most, and 30 s after leaving.
//! - `typing` (B6): 500 letters into the message box, with 500 messages
//!   above it. From the key event to the end of the frame that shows it.
//! - `reconnect` (B11): the connection drops, every dial fails for 5 s, then
//!   the server is back. From there to connected with the message sent in
//!   the meantime on the page, ten times. With `BUDGET_SIGNAL=1` the system
//!   says that the network is back.
//! - `batch` (B13): groups of 100 new messages, then groups of 100 edits,
//!   applied to the open channel of 500 messages.
//!
//! The server is in this process (no network), so its own memory counts too.
//!
//! Run: `BUDGET=typing cargo run --release -p owncord-app --features bench --example budgets`
//!
//! Prints one line that starts with the budget's id, then quits.

#![allow(clippy::print_stdout, reason = "a measurement tool reports on stdout")]

use std::collections::HashSet;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use gpui::{
    AnyWindowHandle, App, AsyncApp, Entity, FrameEvent, FrameTimingCollector, Keystroke,
    PlatformInput, ScrollDelta, ScrollEvent, TouchPhase, point, px, size,
};
use owncord_app::process::metrics;
use owncord_app::{RunConfig, Started};
use owncord_bridge::spawn_tokio;
use owncord_client::ConnectParams;
use owncord_client::images::{BoxFuture, MediaFetch, MediaReply, TransportError};
use owncord_client::types::{
    ChannelId, DeltaGroup, DeltaKind, MessageRow, Rev, SecretString, SessionId, WindowKey,
};
use owncord_testserver::{FakeServer, MemConnector};
use owncord_viewmodel::{ConnectionBadge, ViewModels, fixtures};

const TOKEN: &str = "budget-token";
const WIDTH: f32 = 1280.;
const HEIGHT: f32 = 800.;
const ROWS: u64 = 10_000;
/// How many messages the client keeps of a channel that is read at its end.
const LIVE_ROWS: u64 = 500;
/// A real screenshot of the app.
const PICTURE: &[u8] = include_bytes!("../../../docs/design/110-edit-channel.png");
const PICTURE_SIZE: (u32, u32) = (3880, 1904);

/// Every picture is [`PICTURE`]; counts the different ones asked for.
#[derive(Default)]
struct Photos(Mutex<HashSet<String>>);

impl Photos {
    fn asked(&self) -> usize {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).len()
    }
}

impl MediaFetch for Photos {
    fn fetch(
        &self,
        session: SessionId,
        path: String,
        _: u64,
    ) -> BoxFuture<'_, Result<MediaReply, TransportError>> {
        assert_eq!(Some(session), SessionId::new(1));
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(path);
        Box::pin(async {
            Ok(MediaReply {
                bytes: PICTURE.to_vec(),
                content_type: None,
                animated: false,
            })
        })
    }
}

async fn memory(cx: &AsyncApp) -> u64 {
    cx.background_executor()
        .spawn(async { owncord_bench::own_memory_mb() })
        .await
}

async fn sleep(cx: &AsyncApp, ms: u64) {
    let timer = cx.background_executor().timer(Duration::from_millis(ms));
    timer.await;
}

/// The value `percent` of the way through `v`, which it sorts.
fn at(v: &mut [Duration], percent: usize) -> f64 {
    v.sort_unstable();
    let i = (v.len() * percent).div_ceil(100).saturating_sub(1);
    v.get(i).copied().unwrap_or_default().as_secs_f64() * 1000.
}

fn channel(n: i64) -> Option<ChannelId> {
    ChannelId::new(n)
}

/// Signs `owl` in on `server` over `connector`.
async fn sign_in(
    started: &Started,
    server: &FakeServer,
    connector: &MemConnector,
    cx: &mut AsyncApp,
) -> Option<SessionId> {
    server.add_account(TOKEN, 1, "owl");
    let params = ConnectParams::over_connector(
        "budget".to_owned(),
        Arc::new(connector.clone()),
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
            if let Some(channel) = channel(n) {
                nav.open_channel(session, channel);
            }
            cx.notify();
        });
    });
}

async fn pictures(started: Started, window: AnyWindowHandle, cx: &mut AsyncApp) {
    let photos = Arc::new(Photos::default());
    let fetch = Arc::clone(&photos) as Arc<dyn MediaFetch>;
    cx.update(|cx| owncord_services::init_pictures(fetch, cx));
    let server = FakeServer::new();
    for i in 0..ROWS {
        let author = i64::try_from(i / 2 % 5).unwrap_or(0) + 1;
        if i % 10 == 9 {
            server.post_picture_unheard(1, author, PICTURE_SIZE);
        } else {
            server.post_unheard(1, author, &owncord_bench::message_text(i, 5));
        }
    }
    for i in 0..40 {
        server.post_unheard(2, 2, &format!("Message {i} of the other channel."));
    }
    let connector = MemConnector::new(server.clone());
    let Some(session) = sign_in(&started, &server, &connector, cx).await else {
        return;
    };
    open(&started.models, session, 2, cx);
    sleep(cx, 10_000).await;
    let base = memory(cx).await;
    open(&started.models, session, 1, cx);
    sleep(cx, 2000).await;
    let (mut most, mut events, mut still) = (0, 0_u32, 0_u32);
    let mut seen = photos.asked();
    // Up until ten seconds bring no new picture.
    while still < 10 {
        for _ in 0..60 {
            let event = ScrollEvent {
                position: point(px(WIDTH / 2.), px(HEIGHT / 2.)),
                delta: ScrollDelta::Pixels(point(px(0.), px(180.))),
                touch_phase: TouchPhase::Moved,
                ..Default::default()
            };
            let _ = window.update(cx, |_, window, cx| {
                window.dispatch_event(PlatformInput::Scroll(event), cx);
            });
            events += 1;
            sleep(cx, 16).await;
        }
        most = most.max(memory(cx).await);
        still = if photos.asked() == seen { still + 1 } else { 0 };
        seen = photos.asked();
    }
    open(&started.models, session, 2, cx);
    sleep(cx, 30_000).await;
    println!(
        "B4 rows={ROWS} pictures={seen} scroll_events={events} base_mb={base} most_mb={most} \
         more_mb={} left_mb={} kept_mb={}",
        most.saturating_sub(base),
        memory(cx).await,
        memory(cx).await.saturating_sub(base),
    );
    drop(server);
}

/// `general` of the sample session holds [`LIVE_ROWS`] messages.
fn fill(models: &Entity<ViewModels>, session: SessionId, cx: &mut App) {
    fixtures::load(models, session, 40, cx);
    let Some(general) = channel(fixtures::GENERAL) else {
        return;
    };
    let texts = owncord_bench::channel_texts(LIVE_ROWS, 5);
    let group = DeltaGroup::new(
        session,
        Rev(2),
        vec![DeltaKind::WindowSnapshot {
            window: WindowKey(general),
            rev: Rev(2),
            rows: fixtures::messages_with(fixtures::GENERAL, &texts),
            stale: false,
        }],
    );
    models.update(cx, |m, cx| m.apply_group(group, cx));
}

async fn typing(started: Started, window: AnyWindowHandle, cx: &mut AsyncApp) {
    let Some(session) = SessionId::new(1) else {
        return;
    };
    cx.update(|cx| fill(&started.models, session, cx));
    sleep(cx, 3000).await;
    gpui::set_trace_enabled(true);
    let mut collector = FrameTimingCollector::new();
    let (mut waited, mut drew, mut shown) = (Vec::new(), Vec::new(), Vec::new());
    for n in 0..500 {
        let key = if n % 6 == 5 { "space" } else { "a" };
        let Ok(key) = Keystroke::parse(key) else {
            return;
        };
        let _ = collector.collect_unseen();
        let pressed = Instant::now();
        let _ = window.update(cx, |_, window, cx| window.dispatch_keystroke(key, cx));
        sleep(cx, 90).await;
        let events = collector.collect_unseen();
        let draw = events.iter().find_map(|e| match e {
            FrameEvent::Draw(t) if t.draw_start >= pressed => Some((t.draw_start, t.draw_end)),
            _ => None,
        });
        let present = events.iter().find_map(|e| match e {
            FrameEvent::Present(t) if draw.is_some_and(|(_, end)| t.present_end >= end) => {
                Some(t.present_end)
            }
            _ => None,
        });
        waited.extend(draw.map(|(start, _)| start.saturating_duration_since(pressed)));
        drew.extend(draw.map(|(start, end)| end.saturating_duration_since(start)));
        shown.extend(present.map(|t| t.saturating_duration_since(pressed)));
    }
    gpui::set_trace_enabled(false);
    println!(
        "B6 keys=500 frames={} ms p50={:.1} p99={:.1} max={:.1} (until the draw p50={:.1} p99={:.1}, \
         draw p50={:.1} p99={:.1})",
        shown.len(),
        at(&mut shown, 50),
        at(&mut shown, 99),
        at(&mut shown, 100),
        at(&mut waited, 50),
        at(&mut waited, 99),
        at(&mut drew, 50),
        at(&mut drew, 99),
    );
}

async fn reconnect(started: Started, cx: &mut AsyncApp) {
    let server = FakeServer::new();
    for i in 0..100 {
        server.post(1, i % 3 + 1, &format!("Message {i}."));
    }
    let connector = MemConnector::new(server.clone());
    let Some(session) = sign_in(&started, &server, &connector, cx).await else {
        return;
    };
    open(&started.models, session, 1, cx);
    sleep(cx, 2000).await;
    let mut took = Vec::new();
    let signal = std::env::var("BUDGET_SIGNAL").is_ok();
    for n in 0..10 {
        // Longer than it takes to count as a healthy connection (60 s).
        sleep(cx, 61_000).await;
        connector.fail_next_dials(usize::MAX);
        server.cut_all();
        let text = format!("Written while the connection was gone ({n}).");
        server.post(1, 2, &text);
        sleep(cx, 5000).await;
        connector.fail_next_dials(0);
        let back = Instant::now();
        if signal {
            let _ = started.client.retry_now(session);
        }
        while back.elapsed() < Duration::from_secs(60) {
            let usable = cx.update(|cx| {
                let m = started.models.read(cx);
                let badge = m.servers.read(cx).active().map(|e| e.badge);
                let last = channel(1)
                    .and_then(|c| m.open_window(WindowKey(c)))
                    .and_then(|w| w.read(cx).rows().last())
                    .is_some_and(|r| r.row.content.as_ref() == text);
                badge == Some(ConnectionBadge::Connected) && last
            });
            if usable {
                took.push(back.elapsed());
                break;
            }
            sleep(cx, 20).await;
        }
    }
    println!(
        "B11 signal={signal} drops=10 back={} ms p50={:.0} max={:.0}",
        took.len(),
        at(&mut took, 50),
        at(&mut took, 100),
    );
    drop(server);
}

async fn batch(started: Started, cx: &mut AsyncApp) {
    let (Some(session), Some(general)) = (SessionId::new(1), channel(fixtures::GENERAL)) else {
        return;
    };
    cx.update(|cx| fill(&started.models, session, cx));
    sleep(cx, 3000).await;
    let window = WindowKey(general);
    let texts = owncord_bench::channel_texts(LIVE_ROWS + ROWS, 5);
    let rows = fixtures::messages_with(fixtures::GENERAL, &texts);
    let live = usize::try_from(LIVE_ROWS).unwrap_or(0);
    let (_, fresh) = rows.split_at(live.min(rows.len()));
    // New messages reach the views as one run, and the oldest leave.
    let new: Vec<Vec<DeltaKind>> = rows
        .chunks(100)
        .zip(fresh.chunks(100))
        .map(|(old, new)| {
            vec![
                DeltaKind::MessagesAppended {
                    window,
                    rows: new.to_vec(),
                },
                DeltaKind::MessagesUnloaded {
                    window,
                    keys: old.iter().map(|row| row.key).collect(),
                },
            ]
        })
        .collect();
    let (_, last) = rows.split_at(rows.len().saturating_sub(100));
    let edits = (0..100)
        .map(|n| {
            last.iter()
                .map(|row| {
                    let mut row = MessageRow::clone(row);
                    row.content = format!("Edited {n} times.").into();
                    row.rich = owncord_client::types::rich_of(&row.content);
                    DeltaKind::MessageReplaced {
                        window,
                        row: Arc::new(row),
                    }
                })
                .collect()
        })
        .collect();
    let mut rev = 2;
    for (what, batches) in [("new", new), ("edited", edits)] {
        let mut took = Vec::new();
        for kinds in batches {
            rev += 1;
            let group = DeltaGroup::new(session, Rev(rev), kinds);
            let start = Instant::now();
            started.models.update(cx, |m, cx| m.apply_group(group, cx));
            took.push(start.elapsed());
            sleep(cx, 100).await;
        }
        println!(
            "B13 {what} messages=100 batches={} ms p50={:.2} p99={:.2} max={:.2}",
            took.len(),
            at(&mut took, 50),
            at(&mut took, 99),
            at(&mut took, 100),
        );
    }
}

fn main() {
    metrics::mark_start();
    let budget = std::env::var("BUDGET").unwrap_or_default();
    let config = RunConfig {
        window_size: size(px(WIDTH), px(HEIGHT)),
        on_started: Some(Box::new(move |started, cx| {
            let Some(window) = cx.windows().first().copied() else {
                println!("ERROR no window");
                return;
            };
            cx.spawn(async move |cx: &mut AsyncApp| {
                match budget.as_str() {
                    "pictures" => pictures(started, window, cx).await,
                    "typing" => typing(started, window, cx).await,
                    "reconnect" => reconnect(started, cx).await,
                    "batch" => batch(started, cx).await,
                    _ => println!("ERROR BUDGET is pictures, typing, reconnect or batch"),
                }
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
