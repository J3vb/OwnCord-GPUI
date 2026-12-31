//! Call statistics from the room's `WebRTC` counters.
//!
//! The rules are those of J3vb/OwnCord `Client/src/lib/voice/connectionStats.ts`
//! (AGPL-3.0): the smallest round trip any candidate pair measured, the bytes
//! of the busiest pair, and the audio packet loss over the most recent stretch that carried enough
//! packets to judge, the worse of both directions.

use std::collections::{HashMap, VecDeque};
use std::time::Duration;

use livekit::webrtc::stats::RtcStats;
use owncord_voice_api::{Traffic, VoiceStats};
use tokio::time::Instant;

mod pauses;

use pauses::Pauses;

/// Fewest audio packets a loss is judged over, so that one lost packet of a
/// nearly silent stream does not read as a bad connection.
const LOSS_SAMPLE_FLOOR: u64 = 200;

/// How many past polls the loss may reach back over.
const LOSS_HISTORY_POLLS: usize = 5;

/// Packets of one audio stream since it started.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Packets {
    pub(crate) lost: u64,
    pub(crate) arrived: u64,
    /// The latest estimate; it stays when the stream goes silent.
    pub(crate) jitter_ms: u16,
}

impl Packets {
    /// All that were sent.
    fn total(self) -> u64 {
        self.lost + self.arrived
    }
}

/// One direction of the room's media since it was joined.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Flow {
    /// Of the media streams alone.
    pub(crate) bytes: u64,
    pub(crate) packets: u64,
    /// Everything the connection carried.
    pub(crate) wire_bytes: u64,
}

/// What was decoded of one incoming audio stream since it started.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct Decoded {
    /// Samples that came from the stream itself, not from filling a gap.
    pub(crate) samples: u64,
    /// The sound's energy; stands still in silence.
    pub(crate) energy: f64,
}

/// Audio streams by their stats id.
type Streams = HashMap<String, Packets>;

/// What one look at the room's connections counted.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct RoomCounters {
    /// Round trip to the media server.
    pub(crate) rtt_ms: Option<u32>,
    /// Audio bytes sent since the room was joined.
    pub(crate) audio_bytes_sent: u64,
    /// Every stream this client sends.
    pub(crate) sent: Flow,
    /// Every stream this client receives.
    pub(crate) received: Flow,
    /// What this client receives.
    pub(crate) inbound: Streams,
    /// What the media server receives from this client.
    pub(crate) outbound: Streams,
    /// What was decoded of each incoming audio stream.
    pub(crate) decoded: HashMap<String, Decoded>,
    /// How many pictures of each incoming video stream were decoded.
    pub(crate) pictures: HashMap<String, u32>,
}

/// Reads the counters out of the SDK's reports (both peer connections).
pub(crate) fn read(reports: &[RtcStats]) -> RoomCounters {
    let mut out = RoomCounters::default();
    let mut rtt: Option<f64> = None;
    let mut sent: HashMap<&str, u64> = HashMap::new();
    for report in reports {
        match report {
            RtcStats::CandidatePair(pair) => {
                let ms = pair.candidate_pair.current_round_trip_time * 1000.0;
                // 0 is a measurement too, once an answer came.
                let measured = ms > 0.0 || pair.candidate_pair.responses_received > 0;
                if measured && rtt.is_none_or(|best| ms < best) {
                    rtt = Some(ms);
                }
                let wire = &mut out.sent.wire_bytes;
                *wire = (*wire).max(pair.candidate_pair.bytes_sent);
                let wire = &mut out.received.wire_bytes;
                *wire = (*wire).max(pair.candidate_pair.bytes_received);
            }
            RtcStats::OutboundRtp(s) => {
                out.sent.bytes += s.sent.bytes_sent;
                out.sent.packets += s.sent.packets_sent;
                if s.stream.kind == "audio" {
                    out.audio_bytes_sent += s.sent.bytes_sent;
                    sent.insert(&s.rtc.id, s.sent.packets_sent);
                }
            }
            RtcStats::InboundRtp(s) => {
                out.received.bytes += s.inbound.bytes_received;
                out.received.packets += s.received.packets_received;
                if s.stream.kind != "audio" {
                    (out.pictures).insert(s.rtc.id.clone(), s.inbound.frames_decoded);
                    continue;
                }
                out.inbound.insert(
                    s.rtc.id.clone(),
                    Packets {
                        lost: u64::try_from(s.received.packets_lost).unwrap_or(0),
                        arrived: s.received.packets_received,
                        jitter_ms: whole_ms(s.received.jitter),
                    },
                );
                out.decoded.insert(
                    s.rtc.id.clone(),
                    Decoded {
                        samples: (s.inbound.total_samples_received)
                            .saturating_sub(s.inbound.concealed_samples),
                        energy: s.inbound.total_audio_energy,
                    },
                );
            }
            _ => {}
        }
    }
    for report in reports {
        // The far end's report names our stream by its local id.
        if let RtcStats::RemoteInboundRtp(s) = report
            && s.stream.kind == "audio"
            && let Some(sent) = sent.get(s.remote_inbound.local_id.as_str())
        {
            let lost = u64::try_from(s.received.packets_lost).unwrap_or(0);
            out.outbound.insert(
                s.rtc.id.clone(),
                Packets {
                    lost,
                    arrived: sent.saturating_sub(lost),
                    jitter_ms: whole_ms(s.received.jitter),
                },
            );
        }
    }
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a float cast saturates, and the value is positive"
    )]
    {
        out.rtt_ms = rtt.map(|ms| ms.round().max(1.0) as u32);
    }
    out
}

/// `seconds` in ms.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a float cast saturates, and jitter is not negative"
)]
fn whole_ms(seconds: f64) -> u16 {
    (seconds * 1000.0).round() as u16
}

/// Turns the counters of one room into statistics, poll by poll.
#[derive(Debug)]
pub(crate) struct StatsMeter {
    /// When the last poll was counted.
    at: Instant,
    /// Its bytes: audio sent, all media sent, all media received.
    bytes: [u64; 3],
    /// The streams of the last polls, oldest first; starts with none, so a
    /// stream seen for the first time counts from zero.
    history: VecDeque<(Streams, Streams)>,
    /// What was decoded up to the last poll, sound and pictures.
    decoded: HashMap<String, Decoded>,
    pauses: Pauses,
    pictures: HashMap<String, u32>,
}

impl StatsMeter {
    /// A meter of a room joined at `now`.
    pub(crate) fn new(now: Instant) -> Self {
        Self {
            at: now,
            bytes: [0; 3],
            history: VecDeque::from([Default::default()]),
            decoded: HashMap::new(),
            pauses: Pauses::default(),
            pictures: HashMap::new(),
        }
    }

    /// The microphone sent nothing for a while: what comes after it is judged
    /// anew.
    pub(crate) fn paused(&mut self) {
        self.pauses.paused();
    }

    /// The statistics at `now`.
    pub(crate) fn next(&mut self, counters: RoomCounters, now: Instant) -> VoiceStats {
        let over = now.saturating_duration_since(self.at);
        let bytes = [
            counters.audio_bytes_sent,
            counters.sent.bytes,
            counters.received.bytes,
        ];
        let mut before = self.bytes.into_iter();
        let [audio, sent, received] =
            bytes.map(|now| per_second(now.saturating_sub(before.next().unwrap_or(now)), over));
        (self.at, self.bytes) = (now, bytes);
        let traffic = |flow: Flow, bytes_per_sec| Traffic {
            bytes_per_sec: u32::try_from(bytes_per_sec).unwrap_or(u32::MAX),
            packets: flow.packets,
            total_bytes: flow.wire_bytes,
        };
        let (sent, received) = (
            traffic(counters.sent, sent),
            traffic(counters.received, received),
        );
        let sent_before = self.history.back().map(|last| &last.1);
        let settled =
            (self.pauses).settled(sent_before.unwrap_or(&Streams::new()), &counters.outbound);
        let jitter_ms = self.history.back().map_or(0, |last| {
            active_jitter(&last.0, &counters.inbound).max(active_jitter(&last.1, &settled))
        });
        let loss = recent_loss(self.history.iter().map(|h| &h.0), &counters.inbound).max(
            recent_loss(self.history.iter().map(|h| &h.1), &counters.outbound),
        );
        // A stream seen for the first time says nothing yet.
        let audio_heard = counters.decoded.iter().any(|(id, now)| {
            (self.decoded.get(id))
                .is_some_and(|then| now.samples > then.samples && now.energy > then.energy)
        });
        let video_seen = (counters.pictures.iter())
            .any(|(id, now)| self.pictures.get(id).is_some_and(|then| now > then));
        (self.decoded, self.pictures) = (counters.decoded, counters.pictures);
        self.history
            .push_back((counters.inbound, counters.outbound));
        if self.history.len() > LOSS_HISTORY_POLLS {
            self.history.pop_front();
        }
        VoiceStats {
            rtt_ms: counters.rtt_ms,
            packet_loss_permille: loss,
            jitter_ms,
            sent,
            received,
            audio_send_bps: u32::try_from(audio.saturating_mul(8)).unwrap_or(u32::MAX),
            audio_heard,
            video_seen,
        }
    }
}

fn per_second(bytes: u64, over: Duration) -> u64 {
    let ms = u64::try_from(over.as_millis()).unwrap_or(u64::MAX);
    bytes.saturating_mul(1_000).checked_div(ms).unwrap_or(0)
}

/// The worst jitter among the streams that carried packets since `before`.
fn active_jitter(before: &Streams, now: &Streams) -> u16 {
    now.iter()
        .filter(|(id, p)| {
            let then = before.get(*id).copied().unwrap_or_default();
            p.total() > then.total()
        })
        .map(|(_, p)| p.jitter_ms)
        .max()
        .unwrap_or(0)
}

/// Loss per mille over the most recent stretch of `history` that spans at
/// least [`LOSS_SAMPLE_FLOOR`] packets; 0 when none does (everyone silent).
fn recent_loss<'a>(history: impl DoubleEndedIterator<Item = &'a Streams>, now: &Streams) -> u16 {
    for before in history.rev() {
        let (mut lost, mut total) = (0_u64, 0_u64);
        for (id, packets) in now {
            let then = before.get(id).copied().unwrap_or_default();
            // Duplicates can lower the loss counter.
            let gone = packets.lost.saturating_sub(then.lost);
            lost += gone;
            total += gone + packets.arrived.saturating_sub(then.arrived);
        }
        if total >= LOSS_SAMPLE_FLOOR {
            return u16::try_from(lost.saturating_mul(1000) / total).unwrap_or(1000);
        }
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use livekit::webrtc::stats::{
        CandidatePairStats, InboundRtpStats, OutboundRtpStats, RemoteInboundRtpStats,
    };

    fn streams(lost: u64, arrived: u64) -> Streams {
        HashMap::from([(
            "a".to_owned(),
            Packets {
                lost,
                arrived,
                jitter_ms: 0,
            },
        )])
    }

    #[test]
    fn counters_come_from_the_audio_streams_and_the_fastest_pair() {
        let pair = |rtt: f64| {
            let mut p = CandidatePairStats::default();
            p.candidate_pair.current_round_trip_time = rtt;
            p.candidate_pair.bytes_sent = 1_500;
            p.candidate_pair.bytes_received = 700;
            RtcStats::CandidatePair(p)
        };
        let mut sent = OutboundRtpStats::default();
        sent.rtc.id = "out".into();
        sent.stream.kind = "audio".into();
        sent.sent.bytes_sent = 900;
        sent.sent.packets_sent = 100;
        let mut video = sent.clone();
        video.stream.kind = "video".into();
        let mut far = RemoteInboundRtpStats::default();
        far.rtc.id = "far".into();
        far.stream.kind = "audio".into();
        far.remote_inbound.local_id = "out".into();
        far.received.packets_lost = 10;
        let mut heard = InboundRtpStats::default();
        heard.rtc.id = "in".into();
        heard.stream.kind = "audio".into();
        heard.received.packets_received = 50;
        heard.received.packets_lost = -2;
        heard.received.jitter = 0.0124;
        heard.inbound.bytes_received = 600;
        heard.inbound.total_samples_received = 480;
        heard.inbound.concealed_samples = 80;
        heard.inbound.total_audio_energy = 0.5;
        let mut seen = InboundRtpStats::default();
        seen.rtc.id = "camera".into();
        seen.stream.kind = "video".into();
        seen.inbound.frames_decoded = 30;
        let got = read(&[
            RtcStats::RemoteInboundRtp(far),
            pair(0.0),
            pair(0.0312),
            pair(0.0244),
            RtcStats::OutboundRtp(sent),
            RtcStats::OutboundRtp(video),
            RtcStats::InboundRtp(heard),
            RtcStats::InboundRtp(seen),
        ]);
        assert_eq!(got.rtt_ms, Some(24));
        assert_eq!(got.audio_bytes_sent, 900);
        let packets = |lost, arrived, jitter_ms| Packets {
            lost,
            arrived,
            jitter_ms,
        };
        assert_eq!(got.outbound["far"], packets(10, 90, 0));
        assert_eq!(got.inbound["in"], packets(0, 50, 12));
        let flow = |bytes, packets, wire_bytes| Flow {
            bytes,
            packets,
            wire_bytes,
        };
        assert_eq!(got.sent, flow(1_800, 200, 1_500), "video too");
        assert_eq!(got.received, flow(600, 50, 700), "of the busiest pair");
        assert_eq!(got.decoded["in"].samples, 400, "without the filled gaps");
        assert_eq!(got.pictures, HashMap::from([("camera".to_owned(), 30)]));
        assert_eq!(read(&[pair(0.0)]).rtt_ms, None, "not measured yet");
        let mut quick = CandidatePairStats::default();
        quick.candidate_pair.responses_received = 3;
        let quick = RtcStats::CandidatePair(quick);
        assert_eq!(read(&[quick]).rtt_ms, Some(1), "less than 1 ms");
    }

    #[test]
    fn sound_is_heard_only_when_real_samples_carry_energy() {
        let t0 = Instant::now();
        let mut m = StatsMeter::new(t0);
        let mut poll = |samples, energy| {
            let decoded = HashMap::from([("in".to_owned(), Decoded { samples, energy })]);
            let counters = RoomCounters {
                decoded,
                ..RoomCounters::default()
            };
            m.next(counters, t0).audio_heard
        };
        assert!(!poll(100, 1.0), "nothing to compare with yet");
        assert!(poll(200, 2.0));
        assert!(!poll(300, 2.0), "silence");
        assert!(!poll(300, 3.0), "only filled gaps");
        assert!(poll(400, 4.0));
    }

    #[test]
    fn video_is_seen_while_pictures_are_decoded() {
        let t0 = Instant::now();
        let mut m = StatsMeter::new(t0);
        let mut poll = |id: &str, n| {
            let counters = RoomCounters {
                pictures: HashMap::from([(id.to_owned(), n)]),
                ..RoomCounters::default()
            };
            m.next(counters, t0).video_seen
        };
        assert!(!poll("a", 5), "nothing to compare with yet");
        assert!(poll("a", 9));
        assert!(!poll("a", 9), "it stands still");
        assert!(!poll("b", 40), "another stream");
    }

    #[test]
    fn traffic_is_a_rate_since_the_last_poll_and_totals_since_the_join() {
        let t0 = Instant::now();
        let mut m = StatsMeter::new(t0);
        let mut poll = |n: u32, bytes, wire_bytes| {
            let counters = RoomCounters {
                sent: Flow {
                    bytes,
                    packets: 7,
                    wire_bytes,
                },
                ..RoomCounters::default()
            };
            m.next(counters, t0 + Duration::from_secs(2) * n)
        };
        let s = poll(1, 16_000, 20_000);
        assert_eq!(
            s.sent,
            Traffic {
                bytes_per_sec: 8_000,
                packets: 7,
                total_bytes: 20_000
            }
        );
        assert_eq!(s.received, Traffic::default());
        assert_eq!(poll(2, 18_000, 23_000).sent.bytes_per_sec, 1_000);
        // A connection that was built again counts from zero.
        assert_eq!(poll(3, 500, 600).sent.bytes_per_sec, 0);
    }

    #[test]
    fn jitter_of_a_stream_that_went_silent_does_not_linger() {
        let t0 = Instant::now();
        let mut m = StatsMeter::new(t0);
        let mut poll = |arrived, jitter_ms| {
            let p = Packets {
                lost: 0,
                arrived,
                jitter_ms,
            };
            let counters = RoomCounters {
                outbound: HashMap::from([("far".to_owned(), p)]),
                ..RoomCounters::default()
            };
            m.next(counters, t0).jitter_ms
        };
        assert_eq!(poll(210, 30), 30);
        assert_eq!(poll(220, 35), 35);
        assert_eq!(poll(220, 35), 0);
    }

    #[test]
    fn loss_needs_enough_packets_and_is_the_worse_direction() {
        let t0 = Instant::now();
        let mut m = StatsMeter::new(t0);
        let poll = |m: &mut StatsMeter, n: u32, inbound, outbound| {
            let counters = RoomCounters {
                audio_bytes_sent: u64::from(n) * 8_000,
                inbound,
                outbound,
                ..RoomCounters::default()
            };
            m.next(counters, t0 + Duration::from_secs(2) * n)
        };
        let s = poll(&mut m, 1, streams(1, 99), Streams::new());
        assert_eq!(s.packet_loss_permille, 0, "100 packets say nothing");
        assert_eq!(s.audio_send_bps, 32_000);
        let s = poll(&mut m, 2, streams(10, 190), streams(40, 160));
        assert_eq!(s.packet_loss_permille, 200);
        // A silent stretch ages the loss out of the history.
        let mut last = s;
        for n in 3..=8 {
            last = poll(&mut m, n, streams(10, 190), streams(40, 160));
        }
        assert_eq!(last.packet_loss_permille, 0);
    }
}
