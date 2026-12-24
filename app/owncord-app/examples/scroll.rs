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
//!
//! Prints one `B5 ...` line, then quits.

#![allow(clippy::print_stdout, reason = "a measurement tool reports on stdout")]

use std::time::Duration;

use gpui::{
    App, AsyncApp, FrameEvent, FrameTimingCollector, PlatformInput, ScrollDelta, ScrollEvent,
    TouchPhase, point, px, size,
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

fn run(rows: u64, cx: &mut App) {
    let per_direction = env_u64("SCROLL_FRAMES", 3000);
    let gate = std::env::var("SCROLL_GATE_P99_MS")
        .ok()
        .and_then(|v| v.parse::<f64>().ok());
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
        gpui::set_trace_enabled(false);
        let travelled: f32 = (0..per_direction).map(fling_delta).sum();
        draws.sort_unstable();
        let p99 = percentile(&draws, 0.99);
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
             mean_layout={} mean_prepaint={} mean_paint={}",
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
        );
        let failed = gate.is_some_and(|g| p99.as_secs_f64() * 1000. > g) || draws.is_empty();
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
