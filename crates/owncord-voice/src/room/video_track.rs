//! This client's camera and shared screen in a LiveKit room: what they are
//! published with.
//!
//! The layers and rates follow the current client (J3vb/OwnCord
//! `Client/src-tauri/src/native_voice/session/publish_options.rs`,
//! AGPL-3.0).

use std::sync::Arc;

use livekit::options::{
    DegradationPreference, TrackPublishOptions, VideoCodec, VideoEncoderBackend, VideoEncoding,
    VideoPreset, into_rtp_encodings,
};
use livekit::prelude::{LocalVideoTrack, Room, TrackSource};
use livekit::webrtc::prelude::{I420Buffer, RtcVideoSource, VideoFrame, VideoResolution};
use livekit::webrtc::rtp_parameters::RtpEncodingParameters;
use livekit::webrtc::video_source::native::NativeVideoSource;
use owncord_voice_api::{GivesWay, PictureSize, ShareMode, ShareTest, VideoFormat};

use super::livekit::{Checked, Gate, withdraw};
use super::ready_video::ReadySink;
use super::stream_stats::{self, StreamCounters};
use super::{BoxFuture, LocalVideo};
use crate::outlets::PictureSink;

/// Whether smaller copies go out beside a video, for who draws it small.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Copies {
    Off,
    /// They are wanted, but the limit or the quality has no room for them.
    NoRoom,
    /// As [`Self::NoRoom`], but they go out already: they stay, at a low rate.
    Kept,
    On,
}

/// Who makes a video out of its pictures.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Maker {
    /// libwebrtc, on the processor.
    Software,
    /// libwebrtc, on the graphics card.
    Hardware,
    /// Our own pipeline: it comes ready-made (`docs/architecture/screen-share.md`).
    Ready,
}

/// How one of this client's videos is sent. Most of it changes in place; what
/// does not needs a new publication ([`VideoSpec::fits`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct VideoSpec {
    /// A shared screen, and what matters most in it; the camera without.
    pub(crate) screen: Option<ShareMode>,
    /// The test mode of a shared screen.
    pub(crate) test: Option<ShareTest>,
    pub(crate) format: VideoFormat,
    pub(crate) maker: Maker,
    pub(crate) size: PictureSize,
    pub(crate) fps: u32,
    /// The most to send, in bit/s.
    pub(crate) bitrate: u64,
    pub(crate) copies: Copies,
}

/// The smaller copies: height, bit/s, pictures a second.
const COPIES: [(u32, u64, f64); 3] = [
    (180, 160_000, 15.0),
    (360, 450_000, 20.0),
    (720, 1_700_000, 30.0),
];

/// The one smaller copy of a shared screen, as in [`COPIES`]: the first that
/// is smaller.
const SHARE_COPIES: [(u32, u64, f64); 2] = [(720, 1_200_000, 15.0), (360, 450_000, 15.0)];

/// A shared screen under a limit gets no copy unless this much is left for
/// itself, in bit/s.
const SHARE_BESIDE_COPY: u64 = 1_000_000;

/// A copy that there is no room for gets this part of the rate beside it.
const KEPT_PART: u64 = 4;

/// The SDK takes two copies at most, and one for a small picture.
const TWO_COPIES_FROM: u32 = 960;

impl VideoSpec {
    /// Whether `other` can go out on a publication made with this one. The
    /// format and the number of copies are fixed. A phone that is turned swaps
    /// the sides of its camera's pictures, and a window changes its size all
    /// the time: the track takes both as they are. A shared screen gets
    /// another number of copies only when the user switches them on or off
    /// ([`Self::settled`]). What the encoder takes it for is fixed too.
    pub(crate) fn fits(&self, other: &Self) -> bool {
        let same = (self.format, self.maker) == (other.format, other.maker);
        if self.screen.is_none() || other.screen.is_none() {
            let sides = |PictureSize { width, height }| (width.min(height), width.max(height));
            let of = |s: &Self| (s.screen, sides(s.size), s.copies);
            return same && of(self) == of(other);
        }
        let switched = matches!(
            (self.copies, other.copies),
            (Copies::Off, Copies::On) | (Copies::On | Copies::Kept, Copies::Off)
        );
        same && self.is_still() == other.is_still() && (self.layers().is_some() || !switched)
    }

    /// This one on a publication made with `sent`, which it fits: it has
    /// copies or not as was settled then.
    pub(crate) fn settled(self, sent: &Self) -> Self {
        let copies = match (sent.copies, self.copies) {
            // Switched off meanwhile: switched on later they are wanted anew.
            (Copies::NoRoom, Copies::Off) => Copies::Off,
            (Copies::On | Copies::Kept, Copies::NoRoom) => Copies::Kept,
            (Copies::Kept, Copies::On) => Copies::On,
            (then, _) => then,
        };
        Self { copies, ..self }
    }

    /// Whether a shared screen's copy fits beside it in `budget` bit/s (`0`:
    /// no limit).
    pub(crate) fn share_copy_fits(budget: u64) -> bool {
        let [(_, copy, _), _] = SHARE_COPIES;
        budget == 0 || budget >= copy + SHARE_BESIDE_COPY
    }

    /// The layers inside one VP9 stream, which replace the copies.
    fn layers(&self) -> Option<&'static str> {
        (self.format == VideoFormat::Vp9).then_some(match self.size.height.min(self.size.width) {
            // A screen's text is no use smaller.
            _ if self.screen.is_some() => "L1T3",
            0..=360 => "L1T3",
            361..=720 => "L2T3_KEY",
            _ => "L3T3_KEY",
        })
    }

    /// The smaller copies, smallest first: never larger than the picture,
    /// nor with a higher rate.
    fn copies(&self) -> Vec<VideoPreset> {
        let none = matches!(self.copies, Copies::Off | Copies::NoRoom);
        if none || self.layers().is_some() || self.maker == Maker::Ready {
            return Vec::new();
        }
        let short = self.size.height.min(self.size.width);
        let smaller = |(height, ..): &&(u32, u64, f64)| *height < short;
        let mut copies: Vec<_> = match self.screen {
            None => COPIES.iter().filter(smaller).collect(),
            Some(_) => SHARE_COPIES.iter().find(smaller).into_iter().collect(),
        };
        let mut copies: Vec<_> = copies.drain(..).map(|c| self.copy(c)).collect();
        let most = if self.size.width.max(self.size.height) >= TWO_COPIES_FROM {
            2
        } else {
            1
        };
        copies.drain(..copies.len().saturating_sub(most));
        copies
    }

    fn copy(&self, &(height, rate, fps): &(u32, u64, f64)) -> VideoPreset {
        let rate = match self.copies {
            Copies::Kept => rate.min(self.bitrate / KEPT_PART),
            _ => rate,
        };
        VideoPreset {
            width: height * 16 / 9,
            height,
            encoding: self.at_most(rate, fps),
        }
    }

    fn at_most(&self, rate: u64, fps: f64) -> VideoEncoding {
        VideoEncoding {
            max_bitrate: rate.min(self.bitrate),
            max_framerate: fps.min(f64::from(self.fps)),
        }
    }

    /// What goes out on a publication that was made with `count` streams, the
    /// largest first. A window can have become too small for its copy, which
    /// then has half the size of the window.
    fn streams(&self, count: usize) -> Vec<RtpEncodingParameters> {
        let PictureSize { width, height } = self.size;
        let mut streams = self.copies();
        let most = count.saturating_sub(1);
        streams.drain(..streams.len().saturating_sub(most));
        if self.screen.is_some() && streams.len() < most {
            let half = |&(_, rate, fps): &_| self.copy(&(height.min(width) / 2, rate, fps));
            streams.extend(SHARE_COPIES.last().map(half));
        }
        streams.push(VideoPreset {
            width,
            height,
            encoding: self.at_most(u64::MAX, f64::INFINITY),
        });
        into_rtp_encodings(width, height, &streams)
    }

    /// What gives way when there is too little bandwidth or processor.
    fn gives_way(&self) -> Option<DegradationPreference> {
        let gives_way = match (self.test, self.screen?) {
            (Some(test), _) => test.gives_way,
            (None, ShareMode::Motion) => GivesWay::Size,
            (None, ShareMode::Detail) => GivesWay::Rate,
        };
        Some(match gives_way {
            GivesWay::Size => DegradationPreference::MaintainFramerate,
            GivesWay::Rate => DegradationPreference::MaintainResolution,
            GivesWay::Both => DegradationPreference::Balanced,
        })
    }

    /// Whether the encoder takes it for a screen with text, which it does for
    /// every shared screen unless a test mode says otherwise.
    fn is_still(&self) -> bool {
        let still = |test: ShareTest| test.content == ShareMode::Detail;
        self.screen.is_some() && self.test.is_none_or(still)
    }

    pub(super) fn options(&self) -> TrackPublishOptions {
        let copies = self.copies();
        TrackPublishOptions {
            degradation_preference: self.gives_way(),
            source: if self.screen.is_some() {
                TrackSource::Screenshare
            } else {
                TrackSource::Camera
            },
            video_codec: match self.format {
                VideoFormat::Vp8 => VideoCodec::VP8,
                VideoFormat::H264 => VideoCodec::H264,
                VideoFormat::Vp9 => VideoCodec::VP9,
            },
            video_encoder: match self.maker {
                Maker::Software => VideoEncoderBackend::Software,
                Maker::Hardware => VideoEncoderBackend::Nvenc,
                Maker::Ready => VideoEncoderBackend::PreEncoded,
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
        let source = match self.maker {
            Maker::Ready => NativeVideoSource::new_encoded(size),
            _ => NativeVideoSource::new(size, self.is_still()),
        };
        let name = if self.screen.is_some() {
            "screen"
        } else {
            "camera"
        };
        let track =
            LocalVideoTrack::create_video_track(name, RtcVideoSource::Native(source.clone()));
        (track, source)
    }
}

/// A published camera or screen: its track, and what feeds it.
pub(super) struct LiveKitVideo {
    room: Arc<Room>,
    track: LocalVideoTrack,
    gate: Arc<Gate>,
    sink: Arc<dyn PictureSink>,
}

impl LiveKitVideo {
    pub(super) fn new(
        room: Arc<Room>,
        track: LocalVideoTrack,
        source: NativeVideoSource,
        checked: Checked,
        maker: Maker,
    ) -> Self {
        let gate = Arc::new(Gate::new(&room, checked, track.rtc_track().id()));
        let pictures = VideoSink {
            source,
            gate: gate.clone(),
        };
        let sink: Arc<dyn PictureSink> = match maker {
            Maker::Ready => Arc::new(ReadySink::new(pictures)),
            _ => Arc::new(pictures),
        };
        Self {
            room,
            track,
            gate,
            sink,
        }
    }
}

impl LocalVideo for LiveKitVideo {
    fn sink(&self) -> Arc<dyn PictureSink> {
        self.sink.clone()
    }

    fn follow(&self, spec: &VideoSpec) -> bool {
        let changed = self.track.change_sending(|now| {
            let want = spec.streams(now.encodings.len());
            let mut changed = false;
            for (now, want) in now.encodings.iter_mut().zip(&want) {
                if (now.max_bitrate, now.max_framerate) != (want.max_bitrate, want.max_framerate) {
                    (now.max_bitrate, now.max_framerate) = (want.max_bitrate, want.max_framerate);
                    changed = true;
                }
                // The copy stays the size its rate is meant for.
                let scale = want.scale_resolution_down_by;
                if scale.is_some() && now.scale_resolution_down_by != scale {
                    now.scale_resolution_down_by = scale;
                    changed = true;
                }
            }
            if let Some(first) = spec.gives_way()
                && now.degradation_preference() != Some(first)
            {
                now.set_degradation_preference(first);
                changed = true;
            }
            changed
        });
        if let Err(e) = &changed {
            tracing::warn!(target: "owncord_voice", "own video not changed: {e}");
        }
        changed.is_ok()
    }

    fn counters(&self) -> BoxFuture<Option<StreamCounters>> {
        let track = self.track.clone();
        Box::pin(async move { stream_stats::counters(track.get_stats()).await })
    }

    fn is_published(&self) -> bool {
        self.room
            .local_participant()
            .track_publications()
            .contains_key(&self.track.sid())
    }

    fn withdraw(self: Box<Self>) -> BoxFuture<()> {
        Box::pin(async move {
            withdraw(&self.room, &self.gate, self.track.sid()).await;
        })
    }
}

/// Feeds the track's source while its [`Gate`] is open.
pub(super) struct VideoSink {
    pub(super) source: NativeVideoSource,
    pub(super) gate: Arc<Gate>,
}

impl PictureSink for VideoSink {
    fn picture(&self, frame: &VideoFrame<I420Buffer>) {
        if self.gate.is_open() {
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
            screen: None,
            test: None,
            format: VideoFormat::Vp8,
            maker: Maker::Software,
            size: PictureSize { width, height },
            fps: 30,
            bitrate,
            copies: Copies::On,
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
            copies: Copies::Off,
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
    fn a_shared_screen_goes_out_with_one_copy_when_asked() {
        let share = |width, height, copies| VideoSpec {
            screen: Some(ShareMode::Detail),
            copies,
            ..spec(width, height, 3_000_000)
        };
        for none in [Copies::Off, Copies::NoRoom] {
            assert_eq!(streams(share(1920, 1080, none)), [(1.0, 3_000_000)]);
        }
        assert_eq!(
            streams(share(1920, 1080, Copies::On)),
            [(1.0, 3_000_000), (1.5, 1_200_000)]
        );
        assert_eq!(
            streams(share(1280, 720, Copies::On)),
            [(1.0, 3_000_000), (2.0, 450_000)]
        );
        assert_eq!(streams(share(400, 300, Copies::On)), [(1.0, 3_000_000)]);
        let fits = [0, 2_199_999, 2_200_000].map(VideoSpec::share_copy_fits);
        assert_eq!(fits, [true, false, true]);
    }

    #[test]
    fn a_shared_window_keeps_its_track_when_it_changes_size() {
        let share = VideoSpec {
            screen: Some(ShareMode::Detail),
            ..spec(1280, 720, 3_000_000)
        };
        let smaller = VideoSpec {
            size: PictureSize {
                width: 640,
                height: 480,
            },
            ..share
        };
        assert!(share.fits(&smaller));
        let motion = VideoSpec {
            screen: Some(ShareMode::Motion),
            fps: 60,
            bitrate: 1,
            ..share
        };
        assert!(share.fits(&motion));
        assert!(spec(1280, 720, 1).fits(&spec(1280, 720, 2)));
        assert!(!spec(1280, 720, 1).fits(&spec(640, 480, 1)));
        assert!(!spec(1280, 720, 1).fits(&spec(960, 720, 1)));
        let format = VideoSpec {
            format: VideoFormat::H264,
            ..share
        };
        assert!(!share.fits(&format));
    }

    #[test]
    fn a_test_mode_says_what_gives_way_and_what_the_encoder_takes_it_for() {
        use DegradationPreference::{Balanced, MaintainFramerate, MaintainResolution};
        let share = |mode, test| VideoSpec {
            screen: Some(mode),
            test,
            ..spec(1280, 720, 3_000_000)
        };
        let way = |spec: &VideoSpec| (spec.is_still(), spec.options().degradation_preference);
        for mode in [ShareMode::Detail, ShareMode::Motion] {
            let sent = ShareTest::MODES.map(|(word, test)| {
                let spec = share(mode, Some(test));
                // The size and the rates are those of the share.
                assert_eq!(streams(spec), streams(share(mode, None)));
                let (still, gives_way) = way(&spec);
                (word, still, gives_way.unwrap())
            });
            assert_eq!(
                sent,
                [
                    ("detail-resolution", true, MaintainResolution),
                    ("detail-balanced", true, Balanced),
                    ("detail-framerate", true, MaintainFramerate),
                    ("motion-resolution", false, MaintainResolution),
                    ("motion-balanced", false, Balanced),
                    ("motion-framerate", false, MaintainFramerate),
                ]
            );
        }
        let motion = share(ShareMode::Motion, None);
        assert_eq!(way(&motion), (true, Some(MaintainFramerate)));
        assert_eq!(way(&spec(1280, 720, 1)), (false, None));
    }

    /// What the encoder takes the pictures for is fixed with the track.
    #[test]
    fn a_test_mode_for_moving_pictures_needs_a_track_of_its_own() {
        let share = |word| VideoSpec {
            screen: Some(ShareMode::Detail),
            test: ShareTest::from_setting(word),
            ..spec(1280, 720, 3_000_000)
        };
        assert!(share("legacy").fits(&share("detail-framerate")));
        assert!(share("motion-balanced").fits(&share("motion-framerate")));
        assert!(!share("legacy").fits(&share("motion-resolution")));
        assert!(!share("motion-resolution").fits(&share("detail-resolution")));
    }

    #[test]
    fn an_upright_camera_is_sent_as_one_that_lies_down() {
        for format in [VideoFormat::Vp8, VideoFormat::Vp9] {
            let of = |width, height| VideoSpec {
                format,
                ..spec(width, height, 1_700_000)
            };
            let (upright, lying) = (of(720, 1280), of(1280, 720));
            assert!(upright.fits(&lying) && lying.fits(&upright), "{format:?}");
            assert_eq!(streams(upright), streams(lying), "{format:?}");
            assert_eq!(upright.layers(), lying.layers());
        }
    }

    /// The number of streams of a share is settled when it is published:
    /// after that only the user's own switch changes it.
    #[test]
    fn a_shared_screen_keeps_its_copy_in_a_small_window_and_under_a_limit() {
        use Copies::{Kept, NoRoom, Off, On};
        let share = |copies| VideoSpec {
            screen: Some(ShareMode::Detail),
            copies,
            ..spec(1280, 720, 3_000_000)
        };
        for (sent, now, settled) in [
            (On, On, Some(On)),
            (On, NoRoom, Some(Kept)),
            (On, Off, None),
            (Kept, NoRoom, Some(Kept)),
            (Kept, On, Some(On)),
            (Kept, Off, None),
            (NoRoom, On, Some(NoRoom)),
            (NoRoom, Off, Some(Off)),
            (Off, NoRoom, Some(Off)),
            (Off, On, None),
        ] {
            let (sent, now) = (share(sent), share(now));
            let goes_on = sent.fits(&now).then(|| now.settled(&sent).copies);
            assert_eq!(goes_on, settled, "{sent:?} {now:?}");
        }
        let vp9 = |copies| VideoSpec {
            format: VideoFormat::Vp9,
            ..share(copies)
        };
        assert!(vp9(Off).fits(&vp9(On)), "it has layers instead");

        let sent = |spec: VideoSpec, count| {
            let streams = spec.streams(count).into_iter();
            streams
                .map(|e| (e.scale_resolution_down_by.unwrap(), e.max_bitrate.unwrap()))
                .collect::<Vec<_>>()
        };
        let full = share(On);
        let tiny = VideoSpec {
            size: PictureSize {
                width: 400,
                height: 300,
            },
            bitrate: 400_000,
            ..full
        };
        assert_eq!(sent(full, 2), streams(full));
        assert_eq!(sent(tiny, 2), [(1.0, 400_000), (2.0, 400_000)]);
        assert_eq!(sent(share(Kept), 2), [(1.0, 3_000_000), (2.0, 450_000)]);
        let limited = VideoSpec {
            bitrate: 1_000_000,
            ..share(Kept)
        };
        assert_eq!(sent(limited, 2), [(1.0, 1_000_000), (2.0, 250_000)]);
        assert_eq!(sent(full, 1), [(1.0, 3_000_000)]);
        for (width, height) in [(1920, 1080), (640, 480), (320, 240)] {
            let camera = spec(width, height, 2_000_000);
            assert_eq!(sent(camera, streams(camera).len()), streams(camera));
        }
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
