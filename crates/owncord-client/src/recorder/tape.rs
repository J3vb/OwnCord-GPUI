//! The sound of one recording: Opus in an Ogg file, written while it comes
//! in, with how loud each tenth of a second is (D-471).

use std::time::Duration;

use opus_pure::{
    Application, MAX_PACKET_BYTES, OggOpusWriter, OpusEncoder, OpusHead, OpusTags, Result,
};

/// Samples of a millisecond of mono sound, as the microphone gives it.
const PER_MS: usize = 48;

/// Samples of one Opus packet: 20 ms.
const PACKET: usize = 20 * PER_MS;

/// Samples of one level.
const LEVEL: usize = 100 * PER_MS;

/// Bits a second: transparent for one voice, 1.5 MB for the longest one.
const BITRATE: i32 = 40_000;

pub(super) struct Tape {
    encoder: OpusEncoder,
    file: OggOpusWriter<Vec<u8>>,
    pre_skip: usize,
    packet: Vec<u8>,
    /// Sound that fills no packet yet.
    rest: Vec<i16>,
    samples: usize,
    /// Where it is full.
    most: usize,
    /// The loudest sample of each whole [`LEVEL`], 0 to 1.
    pub(super) levels: Vec<f32>,
    /// The same of the one that is running.
    level: f32,
}

impl Tape {
    /// An empty one that holds `most`.
    pub(super) fn new(most: Duration) -> Result<Self> {
        let mut encoder = OpusEncoder::new(48_000, 1, Application::Voip)?;
        encoder.bitrate_bps = BITRATE;
        let head = OpusHead::for_encoder(&encoder, 48_000);
        Ok(Self {
            pre_skip: head.pre_skip.into(),
            file: OggOpusWriter::with_tags(Vec::new(), head, OpusTags::new())?,
            encoder,
            packet: vec![0; MAX_PACKET_BYTES],
            rest: Vec::with_capacity(PACKET),
            samples: 0,
            most: usize::try_from(most.as_millis()).unwrap_or(0) * PER_MS,
            levels: Vec::new(),
            level: 0.,
        })
    }

    pub(super) fn full(&self) -> bool {
        self.samples >= self.most
    }

    pub(super) fn length(&self) -> Duration {
        Duration::from_millis((self.samples / PER_MS) as u64)
    }

    /// Adds `sound`, as far as it fits.
    pub(super) fn push(&mut self, sound: &[i16]) -> Result<()> {
        for s in sound.iter().take(self.most - self.samples) {
            self.samples += 1;
            self.level = self.level.max(f32::from(s.unsigned_abs()) / 32_768.);
            if self.samples.is_multiple_of(LEVEL) {
                self.levels.push(std::mem::take(&mut self.level));
            }
            self.rest.push(*s);
            if self.rest.len() == PACKET {
                let n = self.encode()?;
                let packet = self.packet.get(..n).unwrap_or_default();
                self.file.write_packet(packet)?;
            }
        }
        Ok(())
    }

    fn encode(&mut self) -> Result<usize> {
        let n = self
            .encoder
            .encode_s16(&self.rest, PACKET, &mut self.packet)?;
        self.rest.clear();
        Ok(n)
    }

    /// The file. The encoder runs `pre_skip` behind, so silence pushes the
    /// last sound out of it; the last page says where the sound ends
    /// (RFC 7845 section 4).
    pub(super) fn finish(mut self) -> Result<Vec<u8>> {
        let end = self.pre_skip + self.samples;
        loop {
            let written = usize::try_from(self.file.granule()).unwrap_or(end);
            let left = end.saturating_sub(written).min(PACKET);
            if left == 0 {
                return self.file.finish();
            }
            self.rest.resize(PACKET, 0);
            let n = self.encode()?;
            let left = u32::try_from(left).unwrap_or(0);
            let packet = self.packet.get(..n).unwrap_or_default();
            self.file.write_packet_with_duration(packet, left)?;
        }
    }
}
