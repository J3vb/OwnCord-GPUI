//! What crosses to the output callback: a remote track's kind, the writing
//! end of its ring, and the commands to the mixer.

use owncord_proto::UserId;
use owncord_voice_api::SharedSound;
use rtrb::{Consumer, Producer};

#[cfg(feature = "test-support")]
use rtrb::RingBuffer;

#[cfg(feature = "test-support")]
use super::super::frames::PEER_RING;

/// One remote track's place in the mixer, named by the control side.
pub type PeerKey = u64;

/// What a remote track carries. Each kind of one person has a volume of its
/// own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Sound {
    /// A microphone, mono.
    Voice,
    /// A shared sound, stereo.
    Shared(SharedSound),
}

impl Sound {
    /// Samples per frame of its tracks, interleaved.
    pub const fn channels(self) -> usize {
        match self {
            Self::Voice => 1,
            Self::Shared(_) => 2,
        }
    }
}

/// What the control side tells the output callback.
pub(crate) enum MixCmd {
    /// A new track: its ring and its peer's gain.
    Add {
        key: PeerKey,
        user: Option<UserId>,
        sound: Sound,
        gain: f32,
        ring: Consumer<i16>,
    },
    /// The track ended.
    Remove(PeerKey),
    /// A peer's gain for one kind of sound (applies to each such track).
    Gain {
        user: UserId,
        sound: Sound,
        gain: f32,
    },
    /// The gain of everything played.
    Master(f32),
    /// Deafen: play nothing, keep the rings empty.
    Deafen(bool),
}

/// The writing end of one peer's ring, held by its track reader.
#[derive(Debug)]
pub struct PeerFeed {
    pub(super) key: PeerKey,
    pub(super) ring: Producer<i16>,
    pub(super) channels: usize,
}

/// The reading end of a feed made by [`PeerFeed::tap`]: what the engine
/// decoded for one remote track, taken off the ring by a test instead of
/// the output callback (the interop test's synthetic playout).
#[cfg(feature = "test-support")]
#[derive(Debug)]
pub struct PeerTap {
    ring: Consumer<i16>,
}

#[cfg(feature = "test-support")]
impl PeerTap {
    /// Moves everything queued onto `out`; returns how many samples.
    pub fn drain(&mut self, out: &mut Vec<i16>) -> usize {
        let queued = self.ring.slots();
        match self.ring.read_chunk(queued) {
            Ok(chunk) => {
                let (a, b) = chunk.as_slices();
                out.extend_from_slice(a);
                out.extend_from_slice(b);
                chunk.commit_all();
                queued
            }
            Err(_) => 0,
        }
    }
}

impl PeerFeed {
    /// A feed read by the caller, not by a mixer (test support: a
    /// synthetic playout that records what the engine decoded).
    #[cfg(feature = "test-support")]
    pub fn tap(key: PeerKey, sound: Sound) -> (Self, PeerTap) {
        let channels = sound.channels();
        let (ring, consumer) = RingBuffer::new(PEER_RING * channels);
        let feed = Self {
            key,
            ring,
            channels,
        };
        (feed, PeerTap { ring: consumer })
    }

    /// The track's key, for [`super::super::AudioIo::remove_peer`].
    pub fn key(&self) -> PeerKey {
        self.key
    }

    /// Queues decoded 48 kHz samples, interleaved in the channels of the
    /// track's [`Sound`]; returns how many did not fit (dropped: no device
    /// is draining the ring). Only whole frames go in, so left and right
    /// never change places.
    pub fn push(&mut self, pcm: &[i16]) -> usize {
        let free = self.ring.slots().min(pcm.len());
        let whole = free - free % self.channels;
        let (fits, _) = pcm.split_at(whole);
        let (_, rest) = self.ring.push_partial_slice(fits);
        pcm.len() - whole + rest.len()
    }
}
