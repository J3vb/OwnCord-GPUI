//! What each small thing that happens costs to draw, on the real app shell
//! with a large server: a key, the pointer moving over a list, somebody who
//! speaks or types, a presence change, a new message. Scrolling has its own
//! measurement (`scroll.rs`).
//!
//! Run: `cargo run --release -p owncord-app --features bench --example ticks`
//!
//! Environment:
//! - `TICKS_MEMBERS` (default 2000), `TICKS_CHANNELS` (default 100): the
//!   size of the server.
//! - `TICKS_CALL=1`: the user is in a voice call with 20 people.
//! - `TICKS_ONLY=name,..`: only these.
//!
//! Prints one line for each: how many frames it drew, their draw time
//! (layout, prepaint and paint, without the GPU submit) and, on Linux, the
//! share of a core that the UI thread used meanwhile.

#![allow(clippy::print_stdout, reason = "a measurement tool reports on stdout")]

use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use gpui::{
    AnyWindowHandle, App, AsyncApp, Entity, FrameEvent, FrameTimingCollector, Keystroke,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PlatformInput, point, px, size,
};
use owncord_app::process::metrics;
use owncord_app::{RunConfig, Started};
use owncord_client::CallStatus;
use owncord_client::types::{
    ChannelId, DeltaGroup, DeltaKind, MessageId, MessageRow, PresenceRow, Rev, SessionId,
    ThreadRow, UnreadRow, UserId, UserStatus, WindowKey,
};
use owncord_viewmodel::{ViewModels, fixtures};

const WIDTH: f32 = 1280.;
const HEIGHT: f32 = 800.;
const LIVE_ROWS: u64 = 500;
const STEPS: u64 = 60;

/// The channel's messages with those of the `message` step after them, made
/// beforehand so the step counts only what the app does.
static LATER: OnceLock<Arc<[Arc<MessageRow>]>> = OnceLock::new();

fn env_u64(name: &str, default: u64) -> u64 {
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

fn percentile(v: &[Duration], percent: usize) -> f64 {
    let i = (v.len() * percent).div_ceil(100).saturating_sub(1);
    v.get(i).copied().unwrap_or_default().as_secs_f64() * 1000.
}

fn apply(models: &Entity<ViewModels>, session: SessionId, kinds: Vec<DeltaKind>, cx: &mut App) {
    let group = DeltaGroup::new(session, Rev(500), kinds);
    models.update(cx, |m, cx| m.apply_group(group, cx));
}

fn load(models: &Entity<ViewModels>, session: SessionId, cx: &mut App) {
    fixtures::load(models, session, 40, cx);
    let count = |name, default| i64::try_from(env_u64(name, default)).unwrap_or(0);
    fixtures::crowd(
        models,
        session,
        count("TICKS_MEMBERS", 2000),
        count("TICKS_CHANNELS", 100),
        cx,
    );
    let Some(general) = ChannelId::new(fixtures::GENERAL) else {
        return;
    };
    let texts = owncord_bench::channel_texts(LIVE_ROWS + STEPS, 5);
    let rows = LATER.get_or_init(|| fixtures::messages_with(fixtures::GENERAL, &texts));
    let live = usize::try_from(LIVE_ROWS).unwrap_or(0).min(rows.len());
    apply(
        models,
        session,
        vec![DeltaKind::WindowSnapshot {
            window: WindowKey(general),
            rev: Rev(2),
            rows: rows[..live].into(),
            stale: false,
        }],
        cx,
    );
    if std::env::var("TICKS_CALL").is_ok() {
        fixtures::lounge(models, session, 20, &[], &[], cx);
        fixtures::call(models, session, Duration::from_secs(60), cx);
    }
}

/// A server that is signed in to and not on screen.
fn away() -> Option<SessionId> {
    SessionId::new(101)
}

/// Signs in to the server in the background.
fn load_away(models: &Entity<ViewModels>, cx: &mut App) {
    let Some(away) = away() else { return };
    models.read(cx).servers.clone().update(cx, |s, cx| {
        s.signed_in("club:8443", "Book club", away);
        cx.notify();
    });
}

/// A reply in thread `id` of channel `parent`, among what `session` knows.
fn reply_in(
    (session, id, parent): (SessionId, i64, i64),
    replies: u64,
    models: &Entity<ViewModels>,
    cx: &mut App,
) {
    let (Some(id), Some(parent)) = (ChannelId::new(id), ChannelId::new(parent)) else {
        return;
    };
    let thread = ThreadRow {
        id,
        parent,
        name: "map vote".into(),
        owner: None,
        starter: None,
        archived: false,
        locked: false,
        auto_archive_minutes: 1440,
        message_count: u32::try_from(replies).unwrap_or(0),
        last_message_at: None,
        created_at: "2026-12-19T09:00:00Z".into(),
        following: Some(true),
        post: None,
    };
    let known = models.read(cx).threads.read(cx).all(session);
    let others = known.iter().filter(|t| t.id != id).cloned();
    let threads = others.chain([Arc::new(thread)]).collect();
    apply(
        models,
        session,
        vec![DeltaKind::ThreadsChanged { threads }],
        cx,
    );
}

type Step = fn(u64, &Entity<ViewModels>, SessionId, AnyWindowHandle, &mut App);

fn move_to(window: AnyWindowHandle, x: f32, y: f32, cx: &mut App) {
    let event = MouseMoveEvent {
        position: point(px(x), px(y)),
        ..Default::default()
    };
    let _ = window.update(cx, |_, window, cx| {
        window.dispatch_event(PlatformInput::MouseMove(event), cx);
    });
}

/// A drag over the messages with the left button, which comes up at the last
/// step.
fn drag(n: u64, window: AnyWindowHandle, cx: &mut App) {
    let (button, position) = (MouseButton::Left, point(px(WIDTH * 0.35), px(down(n))));
    let mut events = Vec::new();
    if n == 0 {
        events.push(PlatformInput::MouseDown(MouseDownEvent {
            button,
            position,
            click_count: 1,
            ..Default::default()
        }));
    }
    events.push(PlatformInput::MouseMove(MouseMoveEvent {
        position,
        pressed_button: Some(button),
        ..Default::default()
    }));
    if n + 1 == STEPS {
        events.push(PlatformInput::MouseUp(MouseUpEvent {
            button,
            position,
            click_count: 1,
            ..Default::default()
        }));
    }
    let _ = window.update(cx, |_, window, cx| {
        for event in events {
            window.dispatch_event(event, cx);
        }
    });
}

fn down(n: u64) -> f32 {
    200. + f32::from(u8::try_from(n % 60).unwrap_or(0)) * 7.
}

const STEPS_LIST: &[(&str, Step)] = &[
    ("nothing", |_, _, _, _, _| {}),
    ("key", |_, _, _, window, cx| {
        if let Ok(key) = Keystroke::parse("a") {
            let _ = window.update(cx, |_, window, cx| window.dispatch_keystroke(key, cx));
        }
    }),
    ("pointer-messages", |n, _, _, w, cx| {
        move_to(w, WIDTH * 0.5, down(n), cx);
    }),
    ("pointer-channels", |n, _, _, w, cx| {
        move_to(w, 100., down(n), cx);
    }),
    ("pointer-members", |n, _, _, w, cx| {
        move_to(w, WIDTH - 60., down(n), cx);
    }),
    ("speaking", |n, models, _, _, cx| {
        let mut status = models.read(cx).voice.read(cx).status().clone();
        if let CallStatus::Held { media, .. } = &mut status {
            media.speaking = (1..=(n % 3) as i64).filter_map(UserId::new).collect();
        }
        models.update(cx, |m, cx| m.set_call_status(status, Instant::now(), cx));
    }),
    ("typing", |n, models, session, _, cx| {
        let who: &[i64] = if n % 2 == 0 { &[2] } else { &[2, 3] };
        fixtures::set_typing(models, session, fixtures::GENERAL, who, cx);
    }),
    ("typing-stays", |n, models, session, _, cx| {
        if n == 0 {
            fixtures::set_typing(models, session, fixtures::GENERAL, &[2], cx);
        }
        if n + 1 == STEPS {
            fixtures::set_typing(models, session, fixtures::GENERAL, &[], cx);
        }
    }),
    ("typing-elsewhere", |n, models, session, _, cx| {
        let who: &[i64] = if n % 2 == 0 { &[2] } else { &[2, 3] };
        fixtures::set_typing(models, session, 1000, who, cx);
    }),
    ("presence", |n, models, session, _, cx| {
        let status = if n % 2 == 0 {
            UserStatus::Online
        } else {
            UserStatus::Idle
        };
        let Some(user) = UserId::new(901) else { return };
        apply(
            models,
            session,
            vec![DeltaKind::PresenceChanged {
                user,
                presence: Arc::new(PresenceRow::new(status)),
            }],
            cx,
        );
    }),
    ("unread-elsewhere", |n, models, session, _, cx| {
        let n = u32::try_from(n).unwrap_or(0);
        fixtures::set_unread(models, session, 1003, n + 1, 0, cx);
    }),
    // A channel with more than the server counts: "99+" stays.
    ("unread-at-cap", |n, models, session, _, cx| {
        let Some(channel) = ChannelId::new(1004) else {
            return;
        };
        let mut unread = UnreadRow::default();
        unread.unread = 100;
        unread.last_message = i64::try_from(n + 1).ok().and_then(MessageId::new);
        let kind = DeltaKind::UnreadChanged { channel, unread };
        apply(models, session, vec![kind], cx);
    }),
    ("typing-away", |n, models, _, _, cx| {
        let who: &[i64] = if n % 2 == 0 { &[2] } else { &[2, 3] };
        if let Some(away) = away() {
            fixtures::set_typing(models, away, fixtures::GENERAL, who, cx);
        }
    }),
    ("unread-away", |n, models, _, _, cx| {
        let n = u32::try_from(n).unwrap_or(0);
        if let Some(away) = away() {
            fixtures::set_unread(models, away, fixtures::GENERAL, n + 1, 0, cx);
        }
    }),
    // The open channel shows neither of these two.
    ("thread-elsewhere", |n, models, session, _, cx| {
        reply_in((session, 2001, 1003), n, models, cx);
    }),
    ("thread-away", |n, models, _, _, cx| {
        if let Some(away) = away() {
            reply_in((away, 2002, fixtures::GENERAL), n, models, cx);
        }
    }),
    ("message", |n, models, session, _, cx| {
        let Some(general) = ChannelId::new(fixtures::GENERAL) else {
            return;
        };
        let at = usize::try_from(LIVE_ROWS + n).unwrap_or(0);
        let next = LATER.get().and_then(|rows| rows.get(at)).cloned();
        apply(
            models,
            session,
            vec![DeltaKind::MessagesAppended {
                window: WindowKey(general),
                rows: next.into_iter().collect(),
            }],
            cx,
        );
    }),
    // The last: what it selects stays.
    ("select", |n, _, _, w, cx| drag(n, w, cx)),
];

async fn sleep(cx: &AsyncApp, ms: u64) {
    let timer = cx.background_executor().timer(Duration::from_millis(ms));
    timer.await;
}

async fn run(started: Started, window: AnyWindowHandle, cx: &mut AsyncApp) {
    let Some(session) = SessionId::new(1) else {
        return;
    };
    let models = started.models.clone();
    cx.update(|cx| {
        load(&models, session, cx);
        load_away(&models, cx);
    });
    sleep(cx, 3000).await;
    let only = std::env::var("TICKS_ONLY").unwrap_or_default();
    let only: Vec<&str> = only.split(',').filter(|s| !s.is_empty()).collect();
    gpui::set_trace_enabled(true);
    let mut collector = FrameTimingCollector::new();
    for (name, step) in STEPS_LIST {
        if !only.is_empty() && !only.contains(name) {
            continue;
        }
        cx.update(|cx| move_to(window, 5., 5., cx));
        sleep(cx, 700).await;
        let _ = collector.collect_unseen();
        let ticks = owncord_bench::main_thread_ticks();
        let from = Instant::now();
        let mut handled = Vec::new();
        for n in 0..STEPS {
            let begin = Instant::now();
            cx.update(|cx| step(n, &models, session, window, cx));
            handled.push(begin.elapsed());
            sleep(cx, 50).await;
        }
        let spent = owncord_bench::main_thread_ticks()
            .zip(ticks)
            .map_or(0, |(now, then)| now.saturating_sub(then));
        let secs = from.elapsed().as_secs_f64();
        let mut draws: Vec<Duration> = collector
            .collect_unseen()
            .iter()
            .filter_map(|e| match e {
                FrameEvent::Draw(t) => Some(t.draw_end.saturating_duration_since(t.draw_start)),
                _ => None,
            })
            .collect();
        draws.sort_unstable();
        handled.sort_unstable();
        println!(
            "TICK {name:<18} frames={:<4} draw_ms p50={:.2} p99={:.2} | handled_ms p50={:.2} p99={:.2} | ui_thread={:.1}%",
            draws.len(),
            percentile(&draws, 50),
            percentile(&draws, 99),
            percentile(&handled, 50),
            percentile(&handled, 99),
            f64::from(u32::try_from(spent).unwrap_or(0)) / secs,
        );
    }
    gpui::set_trace_enabled(false);
}

fn main() {
    metrics::mark_start();
    let config = RunConfig {
        window_size: size(px(WIDTH), px(HEIGHT)),
        on_started: Some(Box::new(move |started, cx| {
            let Some(window) = cx.windows().first().copied() else {
                println!("ERROR no window");
                return;
            };
            cx.spawn(async move |cx: &mut AsyncApp| {
                run(started, window, cx).await;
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
