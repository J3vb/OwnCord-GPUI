//! The connection of the held call in numbers: the card over the voice panel
//! (UI-66) and the Room Info block.
//!
//! The rules are those of J3vb/OwnCord (AGPL-3.0)
//! `Client/src/features/voice/widget/pingHistory.ts` and `statsPane.ts`, and
//! `Client/src/lib/voice/connectionStatsFormat.ts`.

use std::collections::VecDeque;

use owncord_client::types::{CallMedia, EngineState, SessionId, Traffic, VoiceOwner};

use crate::call::panel::{CallQuality, quality};

/// Two minutes of pings, one every two seconds.
pub const PINGS: usize = 60;

/// The rate that fills a direction's meter.
const METER_FULL: f32 = 1_000_000.;

/// The held call's connection.
#[derive(Debug, Clone, PartialEq)]
pub struct CallLink {
    /// The call's session.
    pub session: SessionId,
    /// Media is end-to-end encrypted.
    pub secured: bool,
    /// How many people's sound arrives and does not decrypt.
    pub not_decrypted: usize,
    /// Round trip to the media server in ms.
    pub ping_ms: Option<u32>,
    /// `None` before the first measurement, and while the connection is away.
    pub quality: Option<CallQuality>,
    /// Lost audio in whole percent; 0 under one.
    pub loss_percent: u16,
    /// The pings of the last two minutes, oldest first.
    pub pings: Vec<u32>,
    /// From this client.
    pub sent: Traffic,
    /// To this client.
    pub received: Traffic,
}

impl CallLink {
    pub(crate) fn new(session: SessionId, media: &CallMedia, pings: &Pings) -> Self {
        Self {
            session,
            secured: media.state == Some(EngineState::Connected { secured: true }),
            not_decrypted: media.not_decrypted.len(),
            ping_ms: media.rtt_ms.filter(|ms| *ms > 0),
            quality: (media.measured > 0).then(|| quality(media)),
            loss_percent: match media.loss_permille {
                0..10 => 0,
                n => (n + 5) / 10,
            },
            pings: pings.list.iter().copied().collect(),
            sent: media.sent,
            received: media.received,
        }
    }

    /// The ping graph in a box of width and height 1: `x` from the oldest
    /// (0) to the newest (1), `y` down from the top. The scale starts at 0
    /// ms and has room above the worst ping, so a steady line lies low.
    pub fn graph(&self) -> Vec<(f32, f32)> {
        #[expect(clippy::cast_precision_loss, reason = "pings and a count up to 60")]
        fn float(n: usize) -> f32 {
            n as f32
        }
        let ms = |v: u32| float(usize::try_from(v).unwrap_or(usize::MAX));
        let top = ms(self.pings.iter().copied().max().unwrap_or(1)) * 1.5;
        let last = self.pings.len().saturating_sub(1);
        (self.pings.iter().enumerate())
            .map(|(i, v)| {
                let x = if last == 0 {
                    1.
                } else {
                    float(i) / float(last)
                };
                (x, 1. - ms(*v) / top)
            })
            .collect()
    }
}

/// The pings of one call: the next call, or the same joined again, starts
/// empty.
#[derive(Debug, Default)]
pub(crate) struct Pings {
    list: VecDeque<u32>,
    /// The call, and how many of its measurements were counted.
    of: Option<(VoiceOwner, u32)>,
}

impl Pings {
    /// Takes what `owner`'s call measured.
    pub(crate) fn note(&mut self, owner: VoiceOwner, media: &CallMedia) {
        let before = match self.of {
            Some((of, n)) if of == owner => n,
            _ => {
                self.list.clear();
                0
            }
        };
        self.of = Some((owner, media.measured));
        if media.measured == before || media.measured == 0 {
            return;
        }
        if let Some(ms) = media.rtt_ms.filter(|ms| *ms > 0) {
            if self.list.len() == PINGS {
                self.list.pop_front();
            }
            self.list.push_back(ms);
        }
    }

    /// There is no call.
    pub(crate) fn clear(&mut self) {
        *self = Self::default();
    }
}

/// How full a direction's meter is at `rate`: the square root of its share
/// of 1 MB/s, so that a voice call's few kB/s still show.
#[expect(clippy::cast_precision_loss, reason = "a meter")]
pub fn meter_share(rate: u32) -> f32 {
    (rate as f32 / METER_FULL).sqrt().min(1.)
}

/// `bytes` in one unit with `tenths` as the rounding step below it.
fn tenths(bytes: u64, unit: u64) -> u64 {
    (bytes.saturating_mul(10) + unit / 2) / unit
}

/// A rate in one short value: `640 B/s`, `8.1 kB/s`, `331 kB/s`, `2.4 MB/s`.
pub fn rate_text(bytes_per_sec: u32) -> String {
    let b = u64::from(bytes_per_sec);
    let (kb, mb) = (tenths(b, 1_000), tenths(b, 1_000_000));
    if b < 1_000 {
        format!("{b} B/s")
    } else if kb < 1_000 {
        format!("{}.{} kB/s", kb / 10, kb % 10)
    } else if (b + 500) / 1_000 < 1_000 {
        format!("{} kB/s", (b + 500) / 1_000)
    } else if mb < 100 {
        format!("{}.{} MB/s", mb / 10, mb % 10)
    } else {
        format!("{} MB/s", (b + 500_000) / 1_000_000)
    }
}

/// A total: `512 B`, `6.01 MB`, `1250.00 MB` (powers of 1000, two decimals),
/// as `formatBytes` in J3vb/OwnCord
/// `Client/src/lib/voice/connectionStatsFormat.ts` writes it.
pub fn total_text(bytes: u64) -> String {
    for (unit, name) in [(1_000_000, "MB"), (1_000, "kB")] {
        if bytes >= unit {
            let hundredths = (bytes.saturating_mul(100) + unit / 2) / unit;
            return format!("{}.{:02} {name}", hundredths / 100, hundredths % 100);
        }
    }
    format!("{bytes} B")
}

/// `n` with a comma between thousands.
pub fn count_text(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, d) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(d);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use owncord_client::types::{ChannelId, JoinAttempt, RequestId};

    fn owner(attempt: u64) -> VoiceOwner {
        VoiceOwner {
            session_id: SessionId::new(1).unwrap(),
            channel: ChannelId::new(10).unwrap(),
            join_attempt: JoinAttempt(attempt),
            request_id: RequestId::from_random_bytes([1; 16]),
        }
    }

    fn measured(n: u32, ms: Option<u32>) -> CallMedia {
        CallMedia {
            measured: n,
            rtt_ms: ms,
            ..CallMedia::default()
        }
    }

    #[test]
    fn pings_are_of_one_call_and_of_two_minutes() {
        let mut p = Pings::default();
        p.note(owner(1), &measured(0, None));
        p.note(owner(1), &measured(1, Some(20)));
        // Somebody spoke: the status changed, the measurement did not.
        p.note(owner(1), &measured(1, Some(20)));
        p.note(owner(1), &measured(2, None));
        p.note(owner(1), &measured(3, Some(20)));
        assert_eq!(p.list, [20, 20]);
        // The connection went and came back within the call.
        p.note(owner(1), &measured(0, None));
        p.note(owner(1), &measured(1, Some(30)));
        assert_eq!(p.list, [20, 20, 30]);
        for n in 2..=61 {
            p.note(owner(1), &measured(n, Some(n)));
        }
        assert_eq!((p.list.len(), p.list[0]), (PINGS, 2));
        p.note(owner(2), &measured(1, Some(9)));
        assert_eq!(p.list, [9], "joined again");
    }

    #[test]
    fn the_graph_ends_at_the_right_with_room_above() {
        let session = SessionId::new(1).unwrap();
        let graph = |list: &[u32]| {
            let pings = Pings {
                list: list.iter().copied().collect(),
                of: None,
            };
            CallLink::new(session, &CallMedia::default(), &pings).graph()
        };
        assert!(graph(&[]).is_empty());
        let one = graph(&[20]);
        assert!((one[0].0 - 1.).abs() < 1e-6 && (one[0].1 - 1. / 3.).abs() < 1e-6);
        let g = graph(&[20, 40, 10]);
        assert_eq!([g[0].0, g[1].0, g[2].0], [0., 0.5, 1.]);
        assert!(g[1].1 < g[0].1 && g[0].1 < g[2].1);
    }

    #[test]
    fn numbers_stay_short() {
        let rates = [
            0, 999, 1_000, 8_120, 99_960, 331_250, 999_600, 2_440_000, 12_300_000,
        ];
        let texts = [
            "0 B/s", "999 B/s", "1.0 kB/s", "8.1 kB/s", "100 kB/s", "331 kB/s", "1.0 MB/s",
            "2.4 MB/s", "12 MB/s",
        ];
        assert_eq!(rates.map(rate_text), texts);
        let totals = [0, 512, 1_500, 6_010_000, 1_250_000_000].map(total_text);
        assert_eq!(totals, ["0 B", "512 B", "1.50 kB", "6.01 MB", "1250.00 MB"]);
        assert_eq!(
            [7, 999, 6_204, 1_234_567].map(count_text),
            ["7", "999", "6,204", "1,234,567"]
        );
        assert!(meter_share(0) < 1e-6);
        assert!((meter_share(10_000) - 0.1).abs() < 1e-6);
        assert!((meter_share(u32::MAX) - 1.).abs() < 1e-6);
    }
}
