//! This client's camera in a LiveKit room: what it is published with.
//!
//! The layers and rates follow the current client (J3vb/OwnCord
//! `Client/src-tauri/src/native_voice/session/publish_options.rs`,
//! AGPL-3.0).

use std::sync::Arc;

use livekit::options::{
    TrackPublishOptions, VideoCodec, VideoEncoderBackend, VideoEncoding, VideoPreset,
};
use livekit::prelude::{LocalVideoTrack, Room, TrackSource};
use livekit::webrtc::prelude::{I420Buffer, RtcVideoSource, VideoFrame, VideoResolution};
use livekit::webrtc::video_source::native::NativeVideoSource;
use owncord_voice_api::{PictureSize, VideoFormat};

use super::livekit::{Checked, unpublish};
use super::{BoxFuture, LocalVideo};
use crate::camera::PictureSink;

/// How one of this client's videos is published. Another one needs a new
/// publication: livekit 0.13 changes none of it in place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct VideoSpec {
    /// A shared screen, not the camera.
    pub(crate) screen: bool,
    pub(crate) format: VideoFormat,
    /// The graphics card encodes it.
    pub(crate) hardware: bool,
    pub(crate) size: PictureSize,
    pub(crate) fps: u32,
    /// The most to send, in bit/s.
    pub(crate) bitrate: u64,
    /// Smaller copies go out beside it, for who draws it small.
    pub(crate) copies: bool,
}

/// The smaller copies: height, bit/s, pictures a second.
const COPIES: [(u32, u64, f64); 3] = [
    (180, 160_000, 15.0),
    (360, 450_000, 20.0),
    (720, 1_700_000, 30.0),
];

/// The SDK takes two copies at most, and one for a small picture.
const TWO_COPIES_FROM: u32 = 960;

impl VideoSpec {
    /// The layers inside one VP9 stream, which replace the copies.
    fn layers(&self) -> Option<&'static str> {
        (self.format == VideoFormat::Vp9).then_some(match self.size.height {
            0..=360 => "L1T3",
            361..=720 => "L2T3_KEY",
            _ => "L3T3_KEY",
        })
    }

    /// The smaller copies, smallest first: never larger than the picture,
    /// nor with a higher rate.
    fn copies(&self) -> Vec<VideoPreset> {
        if !self.copies || self.layers().is_some() {
            return Vec::new();
        }
        let short = self.size.height.min(self.size.width);
        let mut copies: Vec<_> = COPIES
            .iter()
            .filter(|(height, ..)| *height < short)
            .map(|&(height, rate, fps)| VideoPreset {
                width: height * 16 / 9,
                height,
                encoding: VideoEncoding {
                    max_bitrate: rate.min(self.bitrate),
                    max_framerate: fps.min(f64::from(self.fps)),
                },
            })
            .collect();
        let most = if self.size.width.max(self.size.height) >= TWO_COPIES_FROM {
            2
        } else {
            1
        };
        copies.drain(..copies.len().saturating_sub(most));
        copies
    }

    pub(super) fn options(&self) -> TrackPublishOptions {
        let copies = self.copies();
        TrackPublishOptions {
            source: if self.screen {
                TrackSource::Screenshare
            } else {
                TrackSource::Camera
            },
            video_codec: match self.format {
                VideoFormat::Vp8 => VideoCodec::VP8,
                VideoFormat::H264 => VideoCodec::H264,
                VideoFormat::Vp9 => VideoCodec::VP9,
            },
            video_encoder: if self.hardware {
                VideoEncoderBackend::Nvenc
            } else {
                VideoEncoderBackend::Software
            },
            video_encoding: Some(VideoEncoding {
                max_bitrate: self.bitrate,
                max_framerate: f64::from(self.fps),
            }),
            scalability_mode: self.layers().map(str::to_owned),
            simulcast: !copies.is_empty(),
            simulcast_layers: Some(copies),
            ..TrackPublishOptions::default()
        }
    }

    /// A new track of this, and what feeds it.
    pub(super) fn track(&self) -> (LocalVideoTrack, NativeVideoSource) {
        let size = VideoResolution {
            width: self.size.width,
            height: self.size.height,
        };
        // Until its first picture, the source feeds the track black ones of
        // its own; the camera's come only through `VideoSink`.
        let source = NativeVideoSource::new(size, self.screen);
        let name = if self.screen { "screen" } else { "camera" };
        let track =
            LocalVideoTrack::create_video_track(name, RtcVideoSource::Native(source.clone()));
        (track, source)
    }
}

/// A published camera: its track and its source.
pub(super) struct LiveKitVideo {
    room: Arc<Room>,
    sink: Arc<VideoSink>,
}

impl LiveKitVideo {
    pub(super) fn new(
        room: Arc<Room>,
        track: LocalVideoTrack,
        source: NativeVideoSource,
        checked: Checked,
    ) -> Self {
        let sink = Arc::new(VideoSink {
            track,
            source,
            checked,
        });
        Self { room, sink }
    }
}

impl LocalVideo for LiveKitVideo {
    fn sink(&self) -> Arc<dyn PictureSink> {
        self.sink.clone()
    }

    fn is_published(&self) -> bool {
        self.room
            .local_participant()
            .track_publications()
            .contains_key(&self.sink.track.sid())
    }

    fn withdraw(self: Box<Self>) -> BoxFuture<()> {
        Box::pin(async move {
            let sid = self.sink.track.sid();
            self.sink.checked.remove(&sid);
            unpublish(&self.room, &sid).await;
        })
    }
}

/// Feeds the track's source while its publication is a checked one.
struct VideoSink {
    track: LocalVideoTrack,
    source: NativeVideoSource,
    checked: Checked,
}

impl PictureSink for VideoSink {
    fn picture(&self, frame: &VideoFrame<I420Buffer>) {
        if self.checked.contains(&self.track.sid()) {
            // Whether the encoder wants this one is its own affair.
            let _ = self.source.capture_frame(frame);
        }
    }
}

#[cfg(test)]
mod tests {
    use livekit::options::compute_video_encodings;

    use super::*;

    fn spec(width: u32, height: u32, bitrate: u64) -> VideoSpec {
        VideoSpec {
            screen: false,
            format: VideoFormat::Vp8,
            hardware: false,
            size: PictureSize { width, height },
            fps: 30,
            bitrate,
            copies: true,
        }
    }

    /// Each stream sent: how much smaller, bit/s.
    fn streams(spec: VideoSpec) -> Vec<(f64, u64)> {
        compute_video_encodings(spec.size.width, spec.size.height, &spec.options())
            .iter()
            .map(|e| (e.scale_resolution_down_by.unwrap(), e.max_bitrate.unwrap()))
            .collect()
    }

    #[test]
    fn a_camera_goes_out_with_smaller_copies() {
        assert_eq!(
            streams(spec(1920, 1080, 4_000_000)),
            [(1.0, 4_000_000), (1.5, 1_700_000), (3.0, 450_000)]
        );
        assert_eq!(
            streams(spec(1280, 720, 1_700_000)),
            [(1.0, 1_700_000), (2.0, 450_000), (4.0, 160_000)]
        );
        assert_eq!(
            streams(spec(640, 360, 600_000)),
            [(1.0, 600_000), (2.0, 160_000)]
        );
        assert_eq!(
            streams(spec(640, 480, 600_000))
                .iter()
                .map(|s| s.1)
                .collect::<Vec<_>>(),
            [600_000, 450_000]
        );
        // Nothing smaller to send: the picture alone.
        assert_eq!(streams(spec(320, 180, 600_000)), [(1.0, 600_000)]);
        let alone = VideoSpec {
            copies: false,
            ..spec(3840, 2160, 8_000_000)
        };
        assert_eq!(streams(alone), [(1.0, 8_000_000)]);
    }

    #[test]
    fn no_copy_is_sent_at_a_higher_rate_than_the_limit() {
        assert_eq!(
            streams(spec(1920, 1080, 300_000))
                .iter()
                .map(|s| s.1)
                .collect::<Vec<_>>(),
            [300_000; 3]
        );
    }

    #[test]
    fn vp9_layers_its_one_stream() {
        let mode = |height| {
            let spec = VideoSpec {
                format: VideoFormat::Vp9,
                ..spec(height * 16 / 9, height, 1_000_000)
            };
            let encodings = compute_video_encodings(1280, 720, &spec.options());
            assert_eq!(encodings.len(), 1);
            encodings[0].scalability_mode.clone().unwrap()
        };
        assert_eq!([360, 720, 1080].map(mode), ["L1T3", "L2T3_KEY", "L3T3_KEY"]);
    }
}
