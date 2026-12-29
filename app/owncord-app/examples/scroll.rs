//! Spike measurement B5 (docs/history/spike-plan.md): CPU-side frame time while a
//! scripted fling scrolls a 10,000-message channel, on the real app shell.
//!
//! The sample session (no client session) opens `general` with 10,000 rows
//! of the `owncord-bench` message mix. Once the first frames are drawn, the
//! run injects trackpad-style wheel events, one per 16 ms: flings that start
//! fast and slow down, up through the whole channel and back down. GPUI's
//! frame timing (`profiler` feature, via this crate's `bench` feature)
//! records each frame's draw (layout, prepaint and paint, without the GPU
//! submit), and the run prints its distribution.
//!
//! Before and after the flings it draws a fixed scene in a window of its own:
//! how long that takes says how fast the machine is, so runs on different
//! machines can be compared (D-594).
//!
//! Run: `cargo run --release -p owncord-app --features bench --example scroll`
//!
//! Environment:
//! - `MEASURE_SIZE=WxH`: window size (default 1280x800).
//! - `SCROLL_ROWS`: channel length (default 10000).
//! - `SCROLL_MEMBERS`: members of the server (default: the sample's five).
//!   With it the server also has `SCROLL_CHANNELS` more channels
//!   (default 100).
//! - `SCROLL_FRAMES`: injected events per direction (default 3000, about
//!   540,000 px).
//! - `SCROLL_GATE_P99_MS`: exit with status 1 when the draw p99 is above it.
//! - `SCROLL_GATE_P99_RATIO`: the same when the draw p99 is above so many times
//!   the median draw of the fixed scene.
//!
//! Prints one `B5 ...` line, then quits.

#![allow(clippy::print_stdout, reason = "a measurement tool reports on stdout")]

use std::time::Duration;

use gpui::{
    App, AppContext as _, AsyncApp, Bounds, Context, FrameEvent, FrameTimingCollector, IntoElement,
    ParentElement as _, PlatformInput, Render, ScrollDelta, ScrollEvent, Styled as _, TouchPhase,
    Window, WindowBounds, WindowOptions, div, point, px, rgb, size,
};
use owncord_app::RunConfig;
use owncord_app::process::metrics;
use owncord_client::types::{ChannelId, DeltaGroup, DeltaKind, Rev, SessionId, WindowKey};
use owncord_viewmodel::fixtures;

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

/// The wheel delta of event `n` of a direction: flings of 40 events that
/// start at 600 px and slow down by 8% per event, like a hard trackpad
/// fling; about 7,200 px each.
fn fling_delta(n: u64) -> f32 {
    let step = i32::try_from(n % 40).unwrap_or(0);
    600. * 0.92_f32.powi(step)
}

fn load(session: SessionId, rows: u64, cx: &mut App, started: &owncord_app::Started) {
    fixtures::load(&started.models, session, 40, cx);
    if let Ok(members) = i64::try_from(env_u64("SCROLL_MEMBERS", 0))
        && members > 0
    {
        let channels = i64::try_from(env_u64("SCROLL_CHANNELS", 100)).unwrap_or(0);
        fixtures::crowd(&started.models, session, members, channels, cx);
    }
    let texts = owncord_bench::channel_texts(rows, 5);
    let Some(general) = ChannelId::new(fixtures::GENERAL) else {
        return;
    };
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
    started.models.update(cx, |m, cx| m.apply_group(group, cx));
}

/// Nearest-rank percentile of sorted `v` (`q` in 0..=1).
fn percentile(v: &[Duration], q: f64) -> Duration {
    if v.is_empty() {
        return Duration::ZERO;
    }
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss,
        reason = "an index into a short list"
    )]
    let rank = ((q * v.len() as f64).ceil() as usize).clamp(1, v.len());
    v.get(rank - 1).copied().unwrap_or_default()
}

fn ms(d: Duration) -> String {
    format!("{:.2}", d.as_secs_f64() * 1000.)
}

/// How often the fixed scene is asked to draw, each time it is shown.
const REFERENCE_FRAMES: usize = 300;

/// The fixed scene: rows of text that change on every frame, with GPUI alone.
/// Its numbers are compared over time, so it stays as it is.
struct Reference {
    frame: usize,
}

impl Render for Reference {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let frame = self.frame;
        let cell = move |row: usize, cell: usize| {
            let n = (frame * 7 + row * 10 + cell) % 5000;
            div()
                .px_1()
                .rounded_md()
                .bg(rgb(0x0030_3040))
                .text_color(rgb(0x00ff_ffff))
                .child(format!("cell {n} text"))
        };
        let rows = (0..40).map(|row| {
            let cells = (0..10).map(move |n| cell(row, n));
            div().flex().gap_1().px_2().children(cells)
        });
        div().size_full().flex().flex_col().children(rows)
    }
}

/// The median draw of the fixed scene.
async fn reference(cx: &mut AsyncApp) -> gpui::Result<Duration> {
    let executor = cx.background_executor().clone();
    let bounds = Bounds::new(point(px(0.), px(0.)), size(px(1280.), px(800.)));
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        ..WindowOptions::default()
    };
    let window = cx
        .update(|cx| cx.open_window(options, |_, cx| cx.new(|_| Reference { frame: 0 })))
        .await?;
    executor.timer(Duration::from_millis(500)).await;
    let mut collector = FrameTimingCollector::new();
    let mut draws = Vec::new();
    for _ in 0..REFERENCE_FRAMES {
        window.update(cx, |scene, _, cx| {
            scene.frame += 1;
            cx.notify();
        })?;
        executor.timer(Duration::from_millis(16)).await;
        for e in collector.collect_unseen() {
            if let FrameEvent::Draw(t) = e {
                draws.push(t.draw_end.saturating_duration_since(t.draw_start));
            }
        }
    }
    window.update(cx, |_, window, _| window.remove_window())?;
    draws.sort_unstable();
    Ok(percentile(&draws, 0.5))
}

/// The limit the environment variable `name` sets, if any.
fn limit(name: &str) -> Option<f64> {
    std::env::var(name).ok().and_then(|v| v.parse().ok())
}

fn run(rows: u64, cx: &mut App) {
    let per_direction = env_u64("SCROLL_FRAMES", 3000);
    let executor = cx.background_executor().clone();
    let at = window_size();
    let position = point(at.width * 0.5, at.height * 0.5);
    cx.spawn(async move |cx: &mut AsyncApp| {
        // Let the first frames and the warm-up parse settle.
        while metrics::frames() == 0 {
            executor.timer(Duration::from_millis(50)).await;
        }
        executor.timer(Duration::from_secs(2)).await;
        let Some(window) = cx.update(|cx| cx.windows().first().copied()) else {
            println!("ERROR no window");
            return;
        };
        gpui::set_trace_enabled(true);
        let before = reference(cx).await;
        let mut collector = FrameTimingCollector::new();
        let mut draws = Vec::new();
        let mut phases = Vec::new();
        for direction in [1.0_f32, -1.0] {
            for n in 0..per_direction {
                let event = ScrollEvent {
                    position,
                    delta: ScrollDelta::Pixels(point(px(0.), px(direction * fling_delta(n)))),
                    touch_phase: TouchPhase::Moved,
                    ..Default::default()
                };
                let _ = window.update(cx, |_, window, cx| {
                    window.dispatch_event(PlatformInput::Scroll(event), cx);
                });
                executor.timer(Duration::from_millis(16)).await;
                for e in collector.collect_unseen() {
                    if let FrameEvent::Draw(t) = e {
                        draws.push(t.draw_end.saturating_duration_since(t.draw_start));
                        phases.push(t.phases);
                    }
                }
            }
        }
        let after = reference(cx).await;
        gpui::set_trace_enabled(false);
        let (Ok(before), Ok(after)) = (before, after) else {
            println!("ERROR the fixed scene did not draw");
            std::process::exit(1);
        };
        let machine = (before + after) / 2;
        let travelled: f32 = (0..per_direction).map(fling_delta).sum();
        draws.sort_unstable();
        let p99 = percentile(&draws, 0.99);
        let ratio = p99.as_secs_f64() / machine.as_secs_f64();
        let over = |limit: u64| {
            draws
                .iter()
                .filter(|d| **d > Duration::from_millis(limit))
                .count()
        };
        let mean = |f: fn(&gpui::DrawPhases) -> Duration| {
            let total: Duration = phases.iter().map(f).sum();
            total / u32::try_from(phases.len().max(1)).unwrap_or(1)
        };
        println!(
            "B5 rows={rows} members={} px_each_way={travelled:.0} frames={} draw_ms p50={} p95={} p99={} max={} over16={} over33={} \
             mean_layout={} mean_prepaint={} mean_paint={} reference={} ratio={ratio:.2}",
            env_u64("SCROLL_MEMBERS", 5),
            draws.len(),
            ms(percentile(&draws, 0.5)),
            ms(percentile(&draws, 0.95)),
            ms(p99),
            ms(draws.last().copied().unwrap_or_default()),
            over(16),
            over(33),
            ms(mean(|p| p.request_layout)),
            ms(mean(|p| p.prepaint)),
            ms(mean(|p| p.paint)),
            ms(machine),
        );
        let failed = draws.is_empty()
            || limit("SCROLL_GATE_P99_MS").is_some_and(|g| p99.as_secs_f64() * 1000. > g)
            || limit("SCROLL_GATE_P99_RATIO").is_some_and(|g| ratio.is_nan() || ratio > g);
        cx.update(|cx| cx.quit());
        if failed {
            println!("B5 gate failed");
            std::process::exit(1);
        }
    })
    .detach();
}

fn main() {
    metrics::mark_start();
    let rows = env_u64("SCROLL_ROWS", 10_000);
    let config = RunConfig {
        window_size: window_size(),
        on_started: Some(Box::new(move |started, cx| {
            if let Some(session) = SessionId::new(1) {
                load(session, rows, cx, &started);
            }
            run(rows, cx);
        })),
        instance: None,
        ..RunConfig::default()
    };
    if let Err(e) = owncord_app::run(config) {
        println!("ERROR {e}");
    }
}
