//! Notices that this client's camera no longer sends pictures, and that it
//! sends them again. It tells what it saw, not why.
//!
//! After J3vb/OwnCord (AGPL-3.0)
//! `Client/src/lib/voice/cameraStallWatchdog.ts`. A copy nobody watches is
//! paused by the media server and does not count, so a camera without
//! viewers never looks stalled.

use std::collections::HashMap;
use std::time::Duration;

use livekit::webrtc::stats::QualityLimitationReason;
use owncord_voice_api::{CameraFacts, CameraFlow, HeldBack};
use tokio::time::Instant;

use crate::room::{Sending, SentCopy, StreamCounters};

/// So long without a new picture in any watched copy is a stall.
const STALLED_AFTER: Duration = Duration::from_secs(2);

/// The readings of the camera in one room.
#[derive(Debug)]
pub(super) struct CameraWatch {
    /// The publication's report: the counters of another start from zero.
    id: String,
    /// The pictures of each watched copy at the last reading.
    frames: HashMap<String, u64>,
    /// When a reading last had new ones.
    sent_at: Instant,
    stalled: bool,
    /// How many copies were watched; `None` while the camera is not sent.
    copies: Option<usize>,
}

impl CameraWatch {
    pub(super) fn new(now: Instant) -> Self {
        Self {
            id: String::new(),
            frames: HashMap::new(),
            sent_at: now,
            stalled: false,
            copies: None,
        }
    }

    /// The camera is not sent.
    pub(super) fn off(&mut self, now: Instant) {
        *self = Self::new(now);
    }

    /// What a reading at `now` says; one that failed, which happens on a busy
    /// computer, says nothing.
    pub(super) fn next(&mut self, camera: Option<StreamCounters>, now: Instant) -> Vec<CameraFlow> {
        let Some((id, sending)) = camera.and_then(|c| Some((c.id, c.sending?))) else {
            return Vec::new();
        };
        if id != self.id {
            *self = Self::new(now);
            self.id = id;
        }
        let mut flows = Vec::new();
        let watched: Vec<&SentCopy> = sending.copies.iter().filter(|c| c.wanted).collect();
        if (self.copies.replace(watched.len())).is_some_and(|before| before != watched.len()) {
            flows.push(CameraFlow::Copies(count(watched.len())));
        }
        let before = std::mem::replace(
            &mut self.frames,
            (watched.iter().map(|c| (c.rid.clone(), c.frames))).collect(),
        );
        let Some(facts) = facts(&sending, &watched) else {
            self.stalled = false;
            return flows;
        };
        let new = |c: &&SentCopy| before.get(&c.rid).is_none_or(|frames| c.frames > *frames);
        if watched.iter().any(new) {
            if std::mem::take(&mut self.stalled) {
                let gap = now.duration_since(self.sent_at);
                flows.push(CameraFlow::Resumed { facts, gap });
            }
            self.sent_at = now;
        } else if !self.stalled && now.duration_since(self.sent_at) >= STALLED_AFTER {
            self.stalled = true;
            flows.push(CameraFlow::Stalled(facts));
        }
        flows
    }
}

fn count(copies: usize) -> u32 {
    u32::try_from(copies).unwrap_or(u32::MAX)
}

/// `None` when nobody watches a copy.
fn facts(sending: &Sending, watched: &[&SentCopy]) -> Option<CameraFacts> {
    let largest = watched.first()?;
    Some(CameraFacts {
        frames_sent: watched.iter().map(|c| c.frames).sum(),
        encoder: sending.encoder.clone(),
        hardware: sending.hardware,
        held_back: match sending.held_back {
            QualityLimitationReason::None => HeldBack::No,
            QualityLimitationReason::Cpu => HeldBack::Computer,
            QualityLimitationReason::Bandwidth => HeldBack::Upload,
            QualityLimitationReason::Other => HeldBack::Other,
        },
        size: largest.size,
        fps: largest.fps,
        copies: count(watched.len()),
    })
}

#[cfg(test)]
mod tests {
    use owncord_voice_api::PictureSize;

    use super::*;
    use crate::room::Layer;

    const SIZE: PictureSize = PictureSize {
        width: 1280,
        height: 720,
    };

    /// A camera in the sizes of `copies`: the pictures of each, and whether
    /// somebody watches it.
    fn camera(id: &str, copies: &[(&str, u64, bool)]) -> Option<StreamCounters> {
        let copies = (copies.iter()).map(|(rid, frames, wanted)| SentCopy {
            rid: (*rid).to_owned(),
            wanted: *wanted,
            size: SIZE,
            fps: 0,
            frames: *frames,
        });
        let sending = Sending {
            layer: Layer::Largest,
            size: SIZE,
            fps: 0,
            target: 0,
            targets: 0,
            encoding: Duration::ZERO,
            held_back: QualityLimitationReason::Cpu,
            encoder: Some("libvpx".into()),
            hardware: false,
            copies: copies.collect(),
        };
        Some(StreamCounters {
            id: id.to_owned(),
            sending: Some(sending),
            ..StreamCounters::default()
        })
    }

    /// Reads every two seconds, and tells what each reading said.
    fn read(readings: Vec<Option<StreamCounters>>) -> Vec<Vec<CameraFlow>> {
        let start = Instant::now();
        let mut watch = CameraWatch::new(start);
        (1..)
            .zip(readings)
            .map(|(i, reading)| watch.next(reading, start + STALLED_AFTER * i))
            .collect()
    }

    fn stalled(frames_sent: u64, copies: u32) -> CameraFacts {
        CameraFacts {
            frames_sent,
            encoder: Some("libvpx".into()),
            hardware: false,
            held_back: HeldBack::Computer,
            size: SIZE,
            fps: 0,
            copies,
        }
    }

    #[test]
    fn a_camera_that_stops_and_goes_on_is_told_once_each() {
        let one = |frames| camera("a", &[("f", frames, true)]);
        let told = read(vec![one(10), one(70), one(70), one(70), one(71), one(130)]);
        assert_eq!(
            told,
            [
                vec![],
                vec![],
                vec![CameraFlow::Stalled(stalled(70, 1))],
                vec![],
                vec![CameraFlow::Resumed {
                    facts: stalled(71, 1),
                    gap: STALLED_AFTER * 3,
                }],
                vec![],
            ]
        );
    }

    #[test]
    fn one_copy_that_goes_on_is_enough() {
        let told = read(vec![
            camera("a", &[("f", 10, true), ("q", 10, true)]),
            camera("a", &[("f", 10, true), ("q", 20, true)]),
            camera("a", &[("f", 10, true), ("q", 20, true)]),
        ]);
        assert_eq!(told[..2], [vec![], vec![]]);
        assert_eq!(told[2], [CameraFlow::Stalled(stalled(30, 2))]);
    }

    /// Edge case: everybody stops watching. The media server pauses every
    /// copy, which is no stall, also when somebody comes back.
    #[test]
    fn a_camera_nobody_watches_is_not_stalled() {
        let told = read(vec![
            camera("a", &[("f", 10, true), ("q", 10, true)]),
            camera("a", &[("f", 10, false), ("q", 10, false)]),
            camera("a", &[("f", 10, false), ("q", 10, false)]),
            camera("a", &[("f", 10, false), ("q", 10, true)]),
        ]);
        assert_eq!(
            told,
            [
                vec![],
                vec![CameraFlow::Copies(0)],
                vec![],
                vec![CameraFlow::Copies(1)],
            ]
        );
    }

    /// Edge case: a new publication (another format, a rejoin) starts to
    /// count from zero, and a camera that is off counts nothing.
    #[test]
    fn a_new_publication_starts_anew() {
        let told = read(vec![
            camera("a", &[("f", 500, true)]),
            camera("b", &[("f", 3, true), ("q", 3, true)]),
        ]);
        assert_eq!(told, vec![Vec::new(); 2]);

        let start = Instant::now();
        let mut watch = CameraWatch::new(start);
        let one = || camera("b", &[("f", 3, true)]);
        assert_eq!(watch.next(one(), start), []);
        let later = start + STALLED_AFTER;
        watch.off(later);
        assert_eq!(watch.next(one(), later), []);
    }

    /// Edge case: a busy computer does not answer in time. The stall goes on,
    /// and its end is told with all of its length.
    #[test]
    fn a_reading_that_fails_changes_nothing() {
        let one = |frames| camera("a", &[("f", frames, true)]);
        let told = read(vec![one(70), one(70), None, one(70), None, one(90)]);
        let quiet = [&told[..1], &told[2..5]].concat();
        assert_eq!(quiet, vec![Vec::new(); 4]);
        assert_eq!(told[1], [CameraFlow::Stalled(stalled(70, 1))]);
        assert_eq!(
            told[5],
            [CameraFlow::Resumed {
                facts: stalled(90, 1),
                gap: STALLED_AFTER * 5,
            }]
        );
    }
}
