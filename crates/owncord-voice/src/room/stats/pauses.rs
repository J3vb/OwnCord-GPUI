//! When the jitter of a stream this client sends counts: not at its start and
//! not after a pause.
//!
//! Nothing is sent while the microphone is muted or opened again, and the
//! media server takes the whole pause for one late packet: its estimate jumps
//! by a sixteenth of it (1563 ms after 25 s, measured with livekit-server) and
//! then loses a sixteenth with each packet. The first packets of a call are
//! further apart too (955 ms after 15 packets, measured with livekit-server).
//! What this client receives does not do that.

use std::collections::HashMap;

use super::Streams;

/// Packets after which nothing of a pause or of the start is left in the
/// estimate, with the second that the media server's report can be behind.
/// Packets and not time, because the estimate fades with each packet: who says
/// nothing sends few, and their jitter counts later.
const SETTLED: u64 = 200;

/// The pauses of the streams this client sends.
#[derive(Debug, Default)]
pub(super) struct Pauses {
    /// The packets of each stream at its last pause.
    at: HashMap<String, u64>,
    /// The microphone paused since the last look.
    paused: bool,
}

impl Pauses {
    /// The microphone pauses, or did since the last look: a pause between
    /// two looks is not seen in the counters.
    pub(super) fn paused(&mut self) {
        self.paused = true;
    }

    /// The streams of `now` whose jitter counts. `before` is the last look.
    pub(super) fn settled(&mut self, before: &Streams, now: &Streams) -> Streams {
        let paused = std::mem::take(&mut self.paused);
        self.at.retain(|id, _| now.contains_key(id));
        for (id, packets) in now {
            let still = before.get(id).is_some_and(|b| b.total() == packets.total());
            if paused || still {
                self.at.insert(id.clone(), packets.total());
            }
        }
        now.iter()
            .filter(|(id, packets)| {
                let from = self.at.get(*id).copied().unwrap_or_default();
                packets.total() >= from + SETTLED
            })
            .map(|(id, packets)| (id.clone(), *packets))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use tokio::time::Instant;

    use super::super::{Packets, RoomCounters, StatsMeter};
    use super::*;

    /// The jitter shown after a look at a sent stream.
    fn look(meter: &mut StatsMeter, arrived: u64, jitter_ms: u16) -> u16 {
        let packets = Packets {
            lost: 0,
            arrived,
            jitter_ms,
        };
        let counters = RoomCounters {
            outbound: HashMap::from([("far".to_owned(), packets)]),
            ..RoomCounters::default()
        };
        meter.next(counters, Instant::now()).jitter_ms
    }

    #[test]
    fn a_pause_is_no_jitter() {
        let mut meter = StatsMeter::new(Instant::now());
        assert_eq!(look(&mut meter, 300, 2), 2);
        for _ in 0..12 {
            assert_eq!(look(&mut meter, 300, 2), 0);
        }
        assert_eq!(look(&mut meter, 324, 1563), 0);
        assert_eq!(look(&mut meter, 424, 62), 0);
        // From here on it is the connection's own.
        assert_eq!(look(&mut meter, 524, 30), 30);
    }

    #[test]
    fn the_start_of_a_call_is_no_jitter() {
        let mut meter = StatsMeter::new(Instant::now());
        assert_eq!(look(&mut meter, 10, 127), 0);
        assert_eq!(look(&mut meter, 15, 955), 0);
        assert_eq!(look(&mut meter, 115, 40), 0);
        assert_eq!(look(&mut meter, 215, 30), 30);
    }

    #[test]
    fn a_pause_between_two_looks_is_none_either() {
        let mut meter = StatsMeter::new(Instant::now());
        assert_eq!(look(&mut meter, 300, 2), 2);
        meter.paused();
        assert_eq!(look(&mut meter, 350, 62), 0);
        assert_eq!(look(&mut meter, 450, 40), 0);
        assert_eq!(look(&mut meter, 550, 40), 40);
    }
}
