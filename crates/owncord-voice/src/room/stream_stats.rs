//! How one camera or screen goes, from the `WebRTC` counters of its track.

mod meter;

use std::sync::Arc;
use std::time::Duration;

use livekit::RoomResult;
use livekit::webrtc::stats::{OutboundRtpStats, QualityLimitationReason, RtcStats};
use owncord_voice_api::PictureSize;

use super::livekit::COUNTERS_TIMEOUT;

pub(crate) use self::meter::{Allowed, StreamMeter};

/// The packets of a stream since it started.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Packets {
    pub(crate) lost: u64,
    pub(crate) arrived: u64,
}

/// Which of the copies of a video tells how it goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Layer {
    /// The largest: the picture itself.
    Largest,
    /// A smaller one, though the largest is wanted: nothing is left for it.
    Starved,
    /// A smaller one: everybody draws it small.
    Smaller,
    /// Nobody wants any.
    Unwanted,
}

/// What this client sends of one of its videos.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Sending {
    pub(crate) layer: Layer,
    pub(crate) size: PictureSize,
    pub(crate) fps: u32,
    /// The most the encoder may make of this copy now, in bit/s.
    pub(crate) target: u64,
    /// The same of all copies.
    pub(crate) targets: u64,
    /// How long the encoder worked on it since it started.
    pub(crate) encoding: Duration,
    pub(crate) held_back: QualityLimitationReason,
    pub(crate) encoder: Option<Arc<str>>,
    /// The encoder saves power: a graphics card's.
    pub(crate) hardware: bool,
    /// Every copy, the largest first.
    pub(crate) copies: Vec<SentCopy>,
}

/// One size a video is sent in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SentCopy {
    /// The SDK's name for it.
    pub(crate) rid: String,
    /// Somebody watches it.
    pub(crate) wanted: bool,
    pub(crate) size: PictureSize,
    pub(crate) fps: u32,
    /// The pictures since the start.
    pub(crate) frames: u64,
}

/// One reading of a track.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct StreamCounters {
    /// The report's name: the counters of another one start from zero.
    pub(crate) id: String,
    pub(crate) bytes: u64,
    /// `None` until the far end told.
    pub(crate) packets: Option<Packets>,
    pub(crate) codec: Option<Arc<str>>,
    /// Only of this client's own.
    pub(crate) sending: Option<Sending>,
    /// The pictures its source gave so far: only of this client's own shared
    /// screen, which the reader of the capture knows.
    pub(crate) captured: Option<u64>,
}

/// Reads a track's counters, in bounded time.
pub(super) async fn counters(
    reports: impl Future<Output = RoomResult<Vec<RtcStats>>>,
) -> Option<StreamCounters> {
    let reports = tokio::time::timeout(COUNTERS_TIMEOUT, reports).await;
    read(&reports.ok()?.ok()?)
}

/// The counters in the reports of one track, whichever way it goes.
fn read(reports: &[RtcStats]) -> Option<StreamCounters> {
    let copies: Vec<_> = (reports.iter())
        .filter_map(|report| match report {
            RtcStats::OutboundRtp(copy) => Some(copy),
            _ => None,
        })
        .collect();
    let arriving = reports.iter().find_map(|report| match report {
        RtcStats::InboundRtp(s) => Some(s),
        _ => None,
    });
    let (codec, mut out) = if let Some(s) = arriving {
        let packets = Packets {
            lost: u64::try_from(s.received.packets_lost).unwrap_or(0),
            arrived: s.received.packets_received,
        };
        let out = StreamCounters {
            id: s.rtc.id.clone(),
            bytes: s.inbound.bytes_received,
            packets: Some(packets),
            ..StreamCounters::default()
        };
        (&s.stream.codec_id, out)
    } else {
        let (layer, told) = telling(&copies)?;
        let out = StreamCounters {
            id: copies.iter().map(|c| &c.rtc.id).min()?.clone(),
            bytes: copies.iter().map(|c| c.sent.bytes_sent).sum(),
            packets: far_end(reports, &copies),
            sending: Some(sending(layer, told, &copies)),
            ..StreamCounters::default()
        };
        (&told.stream.codec_id, out)
    };
    out.codec = reports.iter().find_map(|report| match report {
        RtcStats::Codec(c) if c.rtc.id == *codec => codec_name(&c.codec.mime_type),
        _ => None,
    });
    Some(out)
}

/// Where a copy is in the order of size, by the SDK's names; a video without
/// copies has none.
fn rank(copy: &OutboundRtpStats) -> Option<usize> {
    ["q", "h", "f", ""]
        .iter()
        .position(|rid| *rid == copy.outbound.rid)
}

/// The copy that tells how the video goes.
fn telling<'a>(copies: &[&'a OutboundRtpStats]) -> Option<(Layer, &'a OutboundRtpStats)> {
    let largest = |of: &mut dyn Iterator<Item = &'a OutboundRtpStats>| of.max_by_key(|c| rank(c));
    let all = || copies.iter().copied();
    let first = largest(&mut all())?;
    let goes = |c: &&OutboundRtpStats| c.outbound.active && c.outbound.frames_per_second > 0.0;
    let sent = largest(&mut all().filter(goes));
    Some(match sent {
        _ if !all().any(|c| c.outbound.active) => (Layer::Unwanted, first),
        Some(sent) if std::ptr::eq(sent, first) => (Layer::Largest, first),
        Some(sent) if first.outbound.active => (Layer::Starved, sent),
        Some(sent) => (Layer::Smaller, sent),
        None => (Layer::Largest, first),
    })
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a float cast saturates, and none is negative"
)]
fn sending(layer: Layer, told: &OutboundRtpStats, copies: &[&OutboundRtpStats]) -> Sending {
    let target = |c: &OutboundRtpStats| c.outbound.target_bitrate as u64;
    let size = |c: &OutboundRtpStats| PictureSize {
        width: c.outbound.frame_width,
        height: c.outbound.frame_height,
    };
    let fps = |c: &OutboundRtpStats| c.outbound.frames_per_second.round() as u32;
    let wanted = copies.iter().filter(|c| c.outbound.active);
    let encoder = Some(told.outbound.encoder_implementation.as_str());
    let mut sorted = copies.to_vec();
    sorted.sort_by_key(|c| std::cmp::Reverse(rank(c)));
    Sending {
        layer,
        size: size(told),
        fps: fps(told),
        target: target(told),
        targets: wanted.map(|c| target(c)).sum(),
        encoding: Duration::try_from_secs_f64(told.outbound.total_encode_time).unwrap_or_default(),
        held_back: told.outbound.quality_limitation_reason,
        // Empty or "unknown" until the first picture.
        encoder: encoder
            .filter(|name| !["", "unknown"].contains(name))
            .map(Arc::from),
        hardware: told.outbound.power_efficient_encoder,
        copies: (sorted.into_iter())
            .map(|c| SentCopy {
                rid: c.outbound.rid.clone(),
                wanted: c.outbound.active,
                size: size(c),
                fps: fps(c),
                frames: c.outbound.frames_sent.into(),
            })
            .collect(),
    }
}

/// What the media server says of the packets of `copies`.
fn far_end(reports: &[RtcStats], copies: &[&OutboundRtpStats]) -> Option<Packets> {
    let mut all: Option<Packets> = None;
    for report in reports {
        if let RtcStats::RemoteInboundRtp(s) = report
            && let Some(copy) = (copies.iter()).find(|c| c.rtc.id == s.remote_inbound.local_id)
        {
            let lost = u64::try_from(s.received.packets_lost).unwrap_or(0);
            let packets = all.get_or_insert_default();
            packets.lost += lost;
            packets.arrived += copy.sent.packets_sent.saturating_sub(lost);
        }
    }
    all
}

/// The name people know the format "video/H264" by.
fn codec_name(mime: &str) -> Option<Arc<str>> {
    let name = mime.split_once('/')?.1.to_ascii_uppercase();
    Some(match name.strip_prefix("H26") {
        Some(number) => format!("H.26{number}").into(),
        None => name.into(),
    })
}

#[cfg(test)]
mod tests {
    use livekit::webrtc::stats::{CodecStats, InboundRtpStats, RemoteInboundRtpStats};

    use super::*;

    fn codec(id: &str, mime: &str) -> RtcStats {
        let mut codec = CodecStats::default();
        codec.rtc.id = id.into();
        codec.codec.mime_type = mime.into();
        RtcStats::Codec(codec)
    }

    /// A copy that sends `fps` pictures a second; `None`: nobody wants it.
    fn copy(rid: &str, width: u32, fps: Option<f64>) -> OutboundRtpStats {
        let mut copy = OutboundRtpStats::default();
        copy.rtc.id = format!("out{rid}");
        copy.stream.codec_id = "c1".into();
        copy.sent.bytes_sent = 1_000;
        copy.sent.packets_sent = 10;
        copy.outbound.rid = rid.into();
        copy.outbound.active = fps.is_some();
        copy.outbound.frames_per_second = fps.unwrap_or_default();
        (copy.outbound.frame_width, copy.outbound.frame_height) = (width, width / 2);
        copy.outbound.target_bitrate = f64::from(width) * 1_000.0;
        copy
    }

    #[test]
    fn what_arrives_is_read_with_its_format() {
        let mut s = InboundRtpStats::default();
        s.rtc.id = "in".into();
        s.stream.codec_id = "c2".into();
        s.inbound.bytes_received = 700;
        (s.received.packets_lost, s.received.packets_received) = (3, 97);
        let reports = [
            codec("c1", "video/rtx"),
            RtcStats::InboundRtp(s),
            codec("c2", "video/H264"),
        ];
        let got = read(&reports).unwrap();
        let packets = Packets {
            lost: 3,
            arrived: 97,
        };
        assert_eq!((got.bytes, got.packets), (700, Some(packets)));
        assert_eq!(got.codec.as_deref(), Some("H.264"));
        assert_eq!(got.sending, None);
        assert_eq!(codec_name("video/VP8").as_deref(), Some("VP8"));
        assert_eq!(read(&reports[..1]), None, "nothing goes yet");
    }

    #[test]
    fn the_largest_copy_tells_unless_nobody_wants_it_or_it_gets_nothing() {
        let read = |copies: &[OutboundRtpStats]| {
            let mut far = RemoteInboundRtpStats::default();
            far.remote_inbound.local_id = "outh".into();
            far.received.packets_lost = 2;
            let reports = copies.iter().cloned().map(RtcStats::OutboundRtp);
            let far = [codec("c1", "video/VP8"), RtcStats::RemoteInboundRtp(far)];
            super::read(&reports.chain(far).collect::<Vec<_>>()).unwrap()
        };
        let both = read(&[copy("q", 1280, Some(15.0)), copy("h", 1920, Some(59.6))]);
        assert_eq!(both.bytes, 2_000);
        let packets = Packets {
            lost: 2,
            arrived: 8,
        };
        assert_eq!(both.packets, Some(packets), "of the one that was told of");
        let sending = both.sending.unwrap();
        assert_eq!((sending.layer, sending.fps), (Layer::Largest, 60));
        assert_eq!((sending.target, sending.targets), (1_920_000, 3_200_000));
        for (large, want, width) in [
            (None, Layer::Smaller, 1280),
            (Some(0.0), Layer::Starved, 1280),
        ] {
            let got = read(&[copy("h", 1920, large), copy("q", 1280, Some(15.0))]);
            let got = got.sending.unwrap();
            assert_eq!((got.layer, got.size.width), (want, width));
        }
        let none = read(&[copy("q", 1280, None), copy("h", 1920, None)]);
        assert_eq!(none.sending.unwrap().layer, Layer::Unwanted);
        // One without copies that has not begun.
        let first = read(&[copy("", 0, Some(0.0))]).sending.unwrap();
        assert_eq!(first.layer, Layer::Largest);
    }
}
