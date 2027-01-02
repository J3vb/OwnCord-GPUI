//! The size, rate and bit rate a share is sent with, and what is asked of the
//! system for it.

use owncord_platform::screen::{Method, Output, Request, Shape, Size, SourceId};
use owncord_voice_api::{ScreenShare, ScreenSource, ShareMode, ShareQuality};

/// The most pictures a second a share is sent with.
const MOST_FPS: u32 = 60;

/// The size whose pixels a share may have.
fn largest(quality: ShareQuality) -> Size {
    let (width, height) = match quality {
        ShareQuality::Low | ShareQuality::Medium => (1280, 720),
        ShareQuality::High => (1920, 1080),
        ShareQuality::Source => (u32::MAX, u32::MAX),
    };
    Size { width, height }
}

/// Pictures a second of a share that nobody sees.
const REST_FPS: u32 = 2;

/// Pictures a second: at 30, the quality's own rate.
pub(crate) fn rate(share: &ScreenShare) -> u32 {
    match share.fps.clamp(1, MOST_FPS) {
        30 if share.quality == ShareQuality::Low && share.mode == ShareMode::Detail => 5,
        fps => fps,
    }
}

/// The most a share is sent with, in bit/s.
pub(crate) fn bitrate(share: &ScreenShare) -> u64 {
    let (detail, motion, motion_60) = match share.quality {
        ShareQuality::Low => (1_000_000, 1_500_000, 2_250_000),
        ShareQuality::Medium => (1_800_000, 3_000_000, 4_500_000),
        ShareQuality::High => (3_000_000, 6_000_000, 9_000_000),
        ShareQuality::Source => (5_500_000, 10_000_000, 15_000_000),
    };
    match (share.mode, share.fps) {
        (ShareMode::Motion, 31..) => motion_60,
        (ShareMode::Detail, 31..) => detail * 27 / 20,
        (ShareMode::Motion, 16..) => motion,
        (ShareMode::Detail, 16..) => detail,
        (ShareMode::Motion, _) => motion * 3 / 4,
        (ShareMode::Detail, _) => detail * 3 / 4,
    }
}

pub(super) fn shape(share: &ScreenShare) -> Shape {
    Shape {
        max: largest(share.quality),
        fps: rate(share),
        bitrate: u32::try_from(bitrate(share)).unwrap_or(u32::MAX),
    }
}

/// The source as the system names it; `None` for one that it cannot name.
pub(super) fn source_id(source: ScreenSource) -> Option<SourceId> {
    match source {
        ScreenSource::Screen { monitor } => Some(SourceId::Screen { monitor }),
        ScreenSource::Window { window, process } => Some(SourceId::Window { window, process }),
        ScreenSource::Desktop { ask } => Some(SourceId::Portal { ask }),
        _ => None,
    }
}

/// What a share asks of the system; `None` for a source it cannot name. One
/// that gives video is told on its own when it rests.
pub(super) fn request(share: &ScreenShare, output: Output, rests: bool) -> Option<Request> {
    let mut shape = shape(share);
    if rests && output == Output::Pictures {
        shape.fps = shape.fps.min(REST_FPS);
    }
    Some(Request {
        source: source_id(share.source)?,
        shape,
        output,
        cursor: share.cursor,
        method: Method::Auto,
        priority: true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn share(quality: ShareQuality, mode: ShareMode, fps: u32) -> ScreenShare {
        ScreenShare {
            source: ScreenSource::Screen { monitor: 1 },
            quality,
            mode,
            fps,
            cursor: true,
            copy: false,
            test: None,
        }
    }

    #[test]
    fn a_share_is_sent_at_the_rates_of_the_current_client() {
        use ShareMode::{Detail, Motion};
        use ShareQuality::{High, Low, Medium, Source};
        for (quality, mode, fps, want) in [
            (High, Detail, 30, (30, 3_000_000)),
            (High, Detail, 15, (15, 2_250_000)),
            (High, Detail, 60, (60, 4_050_000)),
            (Low, Detail, 30, (5, 1_000_000)),
            (Low, Motion, 30, (30, 1_500_000)),
            (Medium, Motion, 60, (60, 4_500_000)),
            (Medium, Motion, 15, (15, 2_250_000)),
            (Source, Motion, 240, (60, 15_000_000)),
        ] {
            let share = share(quality, mode, fps);
            assert_eq!((rate(&share), bitrate(&share)), want, "{share:?}");
        }
    }
}
