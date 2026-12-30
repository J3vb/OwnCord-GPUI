//! What the screen says of a stream, from one reading of its counters to the
//! next.

use std::collections::VecDeque;
use std::time::Duration;

use livekit::webrtc::stats::QualityLimitationReason;
use owncord_voice_api::{StreamCopy, StreamInfo, StreamLimit};
use tokio::time::Instant;

use super::{Layer, Packets, Sending, SentCopy, StreamCounters};

/// Fewest packets a loss is judged over.
const LOSS_PACKETS: u64 = 200;

/// The shortest stretch a loss is judged over, so that it does not jump with
/// every reading.
const LOSS_OVER: Duration = Duration::from_secs(5);

/// A limit counts after so many readings in a row that show it, and so does
/// its end.
const STEADY: u32 = 3;

/// What one of this client's own videos may be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Allowed {
    pub(crate) fps: u32,
    /// The most to send, in bit/s.
    pub(crate) bitrate: u64,
    /// The server's limit, where that is why `bitrate` is not more.
    pub(crate) server: Option<u64>,
}

#[derive(Debug, Clone, Copy)]
struct Last {
    at: Instant,
    bytes: u64,
    encoding: Duration,
    captured: Option<u64>,
}

/// Another limit than the one that is said.
#[derive(Debug, Clone, Copy)]
struct Turning {
    to: Option<StreamLimit>,
    readings: u32,
    /// What the encoder might make at the first of them.
    target: u64,
}

/// The readings of one stream while somebody looks at them.
#[derive(Debug)]
pub(crate) struct StreamMeter {
    id: String,
    last: Option<Last>,
    /// The packets at past readings, oldest first; starts with none.
    packets: VecDeque<(Instant, Packets)>,
    limit: Option<StreamLimit>,
    turning: Option<Turning>,
}

impl StreamMeter {
    pub(crate) fn new(now: Instant) -> Self {
        Self {
            id: String::new(),
            last: None,
            packets: [(now, Packets::default())].into(),
            limit: None,
            turning: None,
        }
    }

    /// How the stream goes at `now`; `allowed` for one of this client's own.
    pub(crate) fn next(
        &mut self,
        counters: StreamCounters,
        allowed: Option<Allowed>,
        now: Instant,
    ) -> StreamInfo {
        if counters.id != self.id {
            *self = Self::new(now);
            self.id = counters.id;
        }
        let sending = counters.sending;
        let last = self.last.replace(Last {
            at: now,
            bytes: counters.bytes,
            encoding: sending.as_ref().map_or(Duration::ZERO, |s| s.encoding),
            captured: counters.captured,
        });
        let over = last.map(|last| now.duration_since(last.at));
        let a_second = |count: u64| {
            let ms = u64::try_from(over?.as_millis()).ok()?;
            count.saturating_mul(1_000).checked_div(ms)
        };
        let bps = last
            .and_then(|last| a_second(counters.bytes.saturating_sub(last.bytes).saturating_mul(8)));
        // Another capture counts from zero.
        let captured = (counters.captured.zip(last.and_then(|l| l.captured)))
            .and_then(|(now, then)| a_second(now.checked_sub(then)?));
        if let (Some(sending), Some(allowed), Some(bps)) = (&sending, allowed, bps) {
            // The encoder makes one picture after another: it is at its end
            // when it works all the time.
            let busy = last.zip(over).is_some_and(|(last, over)| {
                sending.encoding.saturating_sub(last.encoding) * 10 >= over * 9
            });
            self.turn(held_back(sending, allowed, bps, busy), sending.target);
        }
        let unwanted = (sending.as_ref()).is_some_and(|s| s.layer == Layer::Unwanted);
        StreamInfo {
            size: (sending.as_ref().map(|s| s.size)).filter(|s| s.height > 0),
            fps: sending.as_ref().map(|s| s.fps),
            captured: captured.and_then(|fps| u32::try_from(fps).ok()),
            encoder: sending.as_ref().and_then(|s| s.encoder.clone()),
            copies: sending.map_or_else(Vec::new, |s| s.copies.iter().filter_map(copy).collect()),
            bps,
            codec: counters.codec,
            loss_permille: counters.packets.and_then(|p| self.loss(p, now)),
            limit: if unwanted {
                Some(StreamLimit::Unwatched)
            } else {
                self.limit
            },
        }
    }

    /// One reading says that `to` holds the stream back.
    fn turn(&mut self, to: Option<StreamLimit>, target: u64) {
        if to == self.limit {
            self.turning = None;
            return;
        }
        let same = self.turning.take().filter(|t| t.to == to);
        let mut turning = same.unwrap_or(Turning {
            to,
            readings: 0,
            target,
        });
        turning.readings += 1;
        if turning.readings < STEADY {
            self.turning = Some(turning);
        } else if to != Some(StreamLimit::Upload) || target <= turning.target / 10 * 11 {
            // Otherwise it still finds out how much the connection takes.
            self.limit = to;
        }
    }

    /// The loss over the last stretch that is long enough and had enough
    /// packets, or since the start.
    fn loss(&mut self, packets: Packets, now: Instant) -> Option<u16> {
        let since = |then: Packets| {
            // Duplicates can lower the count.
            let lost = packets.lost.saturating_sub(then.lost);
            (lost, lost + packets.arrived.saturating_sub(then.arrived))
        };
        while let Some((at, then)) = self.packets.get(1)
            && now.duration_since(*at) >= LOSS_OVER
            && since(*then).1 >= LOSS_PACKETS
        {
            self.packets.pop_front();
        }
        let (lost, all) = since(self.packets.front()?.1);
        if (self.packets.back()).is_some_and(|(_, last)| *last != packets) {
            self.packets.push_back((now, packets));
        }
        (all >= LOSS_PACKETS)
            .then(|| u16::try_from(lost.saturating_mul(1_000) / all).unwrap_or(1_000))
    }
}

/// A size a video goes out in, once it has one.
fn copy(sent: &SentCopy) -> Option<StreamCopy> {
    (sent.size.height > 0).then_some(StreamCopy {
        size: sent.size,
        fps: sent.wanted.then_some(sent.fps),
    })
}

/// Why a video that sends `bps` falls short of what it may be. libwebrtc's own
/// answer is not enough: it has none for a shared screen (G-864).
fn held_back(sending: &Sending, allowed: Allowed, bps: u64, busy: bool) -> Option<StreamLimit> {
    use QualityLimitationReason::{Bandwidth, Cpu};
    let slow = sending.fps * 10 < allowed.fps * 9;
    if sending.held_back == Cpu || (busy && slow) {
        return Some(StreamLimit::Computer);
    }
    // A picture that does not move needs less than it may take.
    let filled = bps >= sending.targets / 4 * 3 || sending.held_back == Bandwidth;
    match sending.layer {
        Layer::Smaller | Layer::Unwanted => None,
        Layer::Starved => Some(StreamLimit::Upload),
        Layer::Largest if !filled => None,
        // With room for the whole rate the target is still up to a sixth
        // below it.
        Layer::Largest if sending.target < allowed.bitrate / 4 * 3 => Some(StreamLimit::Upload),
        Layer::Largest => allowed.server.map(StreamLimit::Server),
    }
}

#[cfg(test)]
mod tests {
    use owncord_voice_api::PictureSize;

    use super::*;

    const ALLOWED: Allowed = Allowed {
        fps: 30,
        bitrate: 3_000_000,
        server: None,
    };

    /// All as it should be.
    fn sending() -> Sending {
        Sending {
            layer: Layer::Largest,
            size: PictureSize {
                width: 1280,
                height: 720,
            },
            fps: 30,
            target: 2_500_000,
            targets: 2_500_000,
            encoding: Duration::ZERO,
            held_back: QualityLimitationReason::None,
            encoder: None,
            hardware: false,
            copies: Vec::new(),
        }
    }

    /// Reads once a second, `bps` sent since the reading before.
    struct Readings {
        meter: StreamMeter,
        at: Instant,
        bytes: u64,
        encoding: Duration,
    }

    impl Readings {
        fn new() -> Self {
            let at = Instant::now();
            Self {
                meter: StreamMeter::new(at),
                at,
                bytes: 0,
                encoding: Duration::ZERO,
            }
        }

        fn next(&mut self, sending: &Sending, bps: u64, busy_ms: u64) -> StreamInfo {
            self.at += Duration::from_secs(1);
            self.bytes += bps / 8;
            self.encoding += Duration::from_millis(busy_ms);
            let sending = Sending {
                encoding: self.encoding,
                ..sending.clone()
            };
            let counters = StreamCounters {
                id: "out".into(),
                bytes: self.bytes,
                sending: Some(sending),
                ..StreamCounters::default()
            };
            self.meter.next(counters, Some(ALLOWED), self.at)
        }
    }

    #[test]
    fn a_rate_needs_two_readings_of_the_same_stream() {
        let start = Instant::now();
        let mut meter = StreamMeter::new(start);
        let mut read = |id: &str, bytes, s| {
            let counters = StreamCounters {
                id: id.into(),
                bytes,
                ..StreamCounters::default()
            };
            meter
                .next(counters, None, start + Duration::from_secs(s))
                .bps
        };
        assert_eq!(read("a", 1_000_000, 1), None);
        assert_eq!(read("a", 1_725_000, 2), Some(5_800_000));
        assert_eq!(read("a", 1_725_000, 2), None, "at once again");
        assert_eq!(read("b", 2_000_000, 3), None, "published again");
        assert_eq!(read("b", 2_001_000, 5), Some(4_000));
    }

    #[test]
    fn the_source_has_a_rate_of_its_own() {
        let start = Instant::now();
        let mut meter = StreamMeter::new(start);
        let mut read = |captured, s| {
            let counters = StreamCounters {
                id: "out".into(),
                captured,
                ..StreamCounters::default()
            };
            let info = meter.next(counters, None, start + Duration::from_secs(s));
            info.captured
        };
        assert_eq!(read(Some(100), 1), None);
        assert_eq!(read(Some(148), 3), Some(24));
        assert_eq!(read(Some(10), 4), None, "another window is shared");
        assert_eq!(read(Some(40), 5), Some(30));
        assert_eq!(read(None, 6), None);
    }

    #[test]
    fn every_size_that_goes_out_is_told() {
        let sent = |height, wanted, fps| SentCopy {
            rid: String::new(),
            wanted,
            size: PictureSize { width: 16, height },
            fps,
            frames: 0,
        };
        let told = |height, fps| StreamCopy {
            size: PictureSize { width: 16, height },
            fps,
        };
        let copies = vec![sent(1080, true, 24), sent(720, false, 0), sent(0, true, 0)];
        let sending = Sending {
            encoder: Some("libvpx".into()),
            copies,
            ..sending()
        };
        let info = Readings::new().next(&sending, 0, 0);
        assert_eq!(info.encoder.as_deref(), Some("libvpx"));
        // The last one has no picture yet.
        assert_eq!(info.copies, [told(1080, Some(24)), told(720, None)]);
    }

    #[test]
    fn loss_is_that_of_the_last_seconds_with_enough_packets() {
        let start = Instant::now();
        let mut meter = StreamMeter::new(start);
        let mut read = |lost, arrived, s| {
            let counters = StreamCounters {
                id: "in".into(),
                packets: Some(Packets { lost, arrived }),
                ..StreamCounters::default()
            };
            let info = meter.next(counters, None, start + Duration::from_secs(s));
            info.loss_permille
        };
        assert_eq!(read(3, 97, 1), None, "100 packets say nothing");
        assert_eq!(read(3, 297, 2), Some(10));
        // A bad second counts for as long as the stretch lasts.
        assert_eq!(read(103, 1_197, 3), Some(79));
        assert_eq!(read(103, 2_197, 6), Some(45));
        assert_eq!(read(103, 3_197, 8), Some(0));
        // A picture that stands still sends little: further back then.
        assert_eq!(read(103, 3_207, 30), Some(0));
        assert_eq!(read(143, 3_357, 31), Some(200));
    }

    /// The numbers are those of a 720p screen with a lot of motion, sent over
    /// a connection of 500 kbit/s and over a fast one.
    #[test]
    fn a_connection_that_takes_too_little_is_told_and_forgotten_after_a_while() {
        let mut r = Readings::new();
        let slow = Sending {
            fps: 2,
            target: 396_667,
            targets: 396_667,
            ..sending()
        };
        r.next(&slow, 0, 100);
        assert_eq!(r.next(&slow, 471_696, 20).limit, None);
        assert_eq!(r.next(&slow, 496_649, 20).limit, None);
        let told = r.next(&slow, 390_955, 20);
        assert_eq!((told.limit, told.fps), (Some(StreamLimit::Upload), Some(2)));
        assert_eq!(
            r.next(&sending(), 3_023_432, 160).limit,
            Some(StreamLimit::Upload),
            "one better second"
        );
        r.next(&sending(), 3_023_432, 160);
        assert_eq!(r.next(&sending(), 2_740_643, 160).limit, None);
        // Little to send: the target of a still picture says nothing.
        for _ in 0..5 {
            assert_eq!(r.next(&slow, 57_000, 160).limit, None);
        }
    }

    /// At the start the rate climbs from second to second.
    #[test]
    fn a_connection_that_is_still_measured_is_no_limit() {
        let mut r = Readings::new();
        r.next(&sending(), 0, 0);
        for target in [
            900, 990, 1_090, 1_200, 1_320, 1_450, 1_600, 1_760, 1_940, 2_130,
        ] {
            let climbing = Sending {
                target: target * 1_000,
                targets: target * 1_000,
                ..sending()
            };
            assert_eq!(r.next(&climbing, target * 1_000, 100).limit, None);
        }
    }

    #[test]
    fn why_a_video_falls_short() {
        use StreamLimit::{Computer, Server, Upload};
        let held = |sending: &Sending, server, bps, busy| {
            let allowed = Allowed { server, ..ALLOWED };
            held_back(sending, allowed, bps, busy)
        };
        let good = sending();
        assert_eq!(held(&good, None, 2_900_000, false), None, "all of it");
        let limit = Some(3_000_000);
        assert_eq!(
            held(&good, limit, 2_900_000, false),
            Some(Server(3_000_000))
        );
        assert_eq!(held(&good, limit, 300_000, false), None, "needs less");
        // The encoder works all the time and does not get there.
        let slow = Sending {
            fps: 24,
            ..good.clone()
        };
        assert_eq!(held(&slow, None, 1_500_000, true), Some(Computer));
        assert_eq!(
            held(&slow, None, 1_500_000, false),
            None,
            "the source is slow"
        );
        assert_eq!(held(&good, None, 1_500_000, true), None, "it just manages");
        let says = Sending {
            held_back: QualityLimitationReason::Cpu,
            ..good.clone()
        };
        assert_eq!(held(&says, None, 1_500_000, false), Some(Computer));
        // Nothing is left for the largest copy; or nobody wants it.
        let copy = |layer| Sending {
            layer,
            target: 900_000,
            targets: 900_000,
            ..good.clone()
        };
        assert_eq!(
            held(&copy(Layer::Starved), limit, 900_000, false),
            Some(Upload)
        );
        assert_eq!(held(&copy(Layer::Smaller), limit, 900_000, false), None);
    }

    #[test]
    fn a_video_that_nobody_wants_says_so_at_once() {
        let unwanted = Sending {
            layer: Layer::Unwanted,
            ..sending()
        };
        let info = Readings::new().next(&unwanted, 0, 0);
        assert_eq!(info.limit, Some(StreamLimit::Unwatched));
    }
}
