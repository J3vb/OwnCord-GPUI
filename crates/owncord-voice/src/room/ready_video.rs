//! Feeds a track with video our own pipeline made (`docs/architecture/screen-share.md`).

use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use livekit::webrtc::prelude::{I420Buffer, VideoFrame, VideoResolution};
use livekit::webrtc::video_frame::{EncodedFrameType, EncodedVideoCodec, EncodedVideoFrame};
use owncord_platform::screen::Encoded;

use super::video_track::VideoSink;
use crate::outlets::PictureSink;
use crate::screen::Asks;

/// Hands ready-made video to the track, and says what the call asks of who
/// makes it.
pub(super) struct ReadySink {
    to: VideoSink,
    /// What fits, in bit/s, as last told; 0 is not known.
    fits: AtomicU64,
    /// A moment on both clocks: the source counts on the one of the day.
    clocks: (Instant, i64),
    /// When the last picture was from, on that clock.
    last: AtomicI64,
}

impl ReadySink {
    pub(super) fn new(to: VideoSink) -> Self {
        let day = SystemTime::now().duration_since(UNIX_EPOCH);
        let day = day.map_or(1, |d| micros(d).max(1));
        Self {
            to,
            fits: AtomicU64::new(0),
            clocks: (Instant::now(), day),
            last: AtomicI64::new(0),
        }
    }

    /// When a picture is from. Each is later than the one before, or
    /// libwebrtc leaves it out: one that is sent again is from now.
    fn time(&self, picture: &Encoded) -> i64 {
        let (then, day) = self.clocks;
        let at = if picture.repeat {
            Instant::now()
        } else {
            picture.at
        };
        let at = day + micros(at.saturating_duration_since(then));
        let last = self.last.load(Ordering::Relaxed);
        let at = at.max(last + 1);
        self.last.store(at, Ordering::Relaxed);
        at
    }
}

fn micros(time: Duration) -> i64 {
    i64::try_from(time.as_micros()).unwrap_or(i64::MAX / 2)
}

impl PictureSink for ReadySink {
    /// The track takes only video.
    fn picture(&self, _: &VideoFrame<I420Buffer>) {}

    fn open(&self) -> bool {
        self.to.gate.is_open()
    }

    fn ready(&self, picture: &Encoded) -> bool {
        self.open()
            && self.to.source.capture_encoded_frame(&EncodedVideoFrame {
                codec: EncodedVideoCodec::H264,
                payload: &picture.bytes,
                timestamp_us: self.time(picture),
                frame_type: if picture.key {
                    EncodedFrameType::Key
                } else {
                    EncodedFrameType::Delta
                },
                resolution: VideoResolution {
                    width: picture.size.width,
                    height: picture.size.height,
                },
                frame_metadata: None,
            })
    }

    fn asks(&self) -> Asks {
        let source = &self.to.source;
        // Nothing fits while the connection is down, which says nothing of
        // what does later.
        let told = source.take_rate_control_request();
        let told = told.map(|r| r.target_bitrate_bps);
        if let Some(fits) = told.filter(|fits| *fits > 0) {
            self.fits.store(fits, Ordering::Relaxed);
        }
        let fits = self.fits.load(Ordering::Relaxed);
        Asks {
            keyframe: source.take_keyframe_request(),
            bitrate: (fits > 0).then_some(fits),
        }
    }
}
