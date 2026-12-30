//! Decoding a clip (D-156): symphonia reads the container (Ogg, WebM,
//! WAV, MP3) and decodes Vorbis, MP3 and PCM; opus-pure decodes Opus, which
//! symphonia does not. The result is 16-bit samples at the file's own rate.

use std::io::Cursor;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use opus_pure::OpusDecoder;
use symphonia::core::codecs::CodecParameters;
use symphonia::core::codecs::audio::well_known::{CODEC_ID_OPUS, CODEC_ID_VORBIS};
use symphonia::core::codecs::audio::{AudioCodecParameters, AudioDecoder, AudioDecoderOptions};
use symphonia::core::errors::Error as SymError;
use symphonia::core::formats::probe::{Hint, Probe};
use symphonia::core::formats::{FormatOptions, FormatReader, TrackType};
use symphonia::core::io::{MediaSourceStream, MediaSourceStreamOptions};
use symphonia::core::meta::MetadataOptions;
use symphonia::core::packet::Packet;
use symphonia::core::units::TimeBase;
use symphonia::default::formats::{MkvReader, MpaReader, OggReader, WavReader};

use super::{ogg, vorbis, wav, webm};

/// The most samples (all channels) a decoded clip may hold: 32 MiB of
/// 16-bit samples, almost 3 minutes of 48 kHz stereo. The buffer grows in
/// steps up to this and never past it. A longer clip is a
/// [`LongClip`](super::LongClip).
pub const MAX_CLIP_SAMPLES: usize = 16 * 1024 * 1024;

/// The first step of the sample buffer: 10 s of 48 kHz stereo.
const FIRST_STEP: usize = 960_000;

/// Opus always decodes at 48 kHz here.
const OPUS_RATE: u32 = 48_000;
/// The longest Opus packet: 120 ms at 48 kHz.
const OPUS_MAX_FRAMES: usize = 5_760;

/// A decoded clip: interleaved 16-bit samples at `rate`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Clip {
    rate: u32,
    channels: u16,
    samples: Vec<i16>,
}

impl Clip {
    /// A clip from interleaved samples. `rate` and `channels` are at least 1.
    pub fn new(rate: u32, channels: u16, samples: Vec<i16>) -> Self {
        Self {
            rate: rate.max(1),
            channels: channels.max(1),
            samples,
        }
    }

    /// Frames per second.
    pub fn rate(&self) -> u32 {
        self.rate
    }

    /// Channels per frame.
    pub fn channels(&self) -> u16 {
        self.channels
    }

    /// Interleaved samples.
    pub fn samples(&self) -> &[i16] {
        &self.samples
    }

    /// Frames in the clip.
    pub fn frames(&self) -> u64 {
        (self.samples.len() / usize::from(self.channels)) as u64
    }

    /// How long the clip plays.
    pub fn duration(&self) -> Duration {
        super::length(self.frames(), self.rate)
    }
}

/// Why a clip did not decode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipError {
    /// The file did not arrive (network, gone, too large).
    Fetch,
    /// Not a container or codec this client plays.
    Unsupported,
    /// The file is damaged or holds no sound.
    Corrupt,
    /// Longer than [`MAX_CLIP_SAMPLES`], or no memory for it.
    TooLong,
    /// Stopped: the user moved on.
    Cancelled,
}

/// A file's bytes, read from several places at once: only what its sound
/// needs, whatever else the file holds.
#[derive(Clone)]
pub(super) struct SharedBytes(Arc<Vec<u8>>);

impl SharedBytes {
    pub(super) fn new(bytes: Vec<u8>) -> Result<Self, ClipError> {
        let bytes = if webm::is_webm(&bytes) {
            webm::sound_only(bytes)?
        } else if ogg::is_ogg(&bytes) {
            ogg::sound_only(bytes)?
        } else if wav::is_wav(&bytes) {
            wav::sound_only(bytes)?
        } else {
            bytes
        };
        Ok(Self(Arc::new(bytes)))
    }
}

impl AsRef<[u8]> for SharedBytes {
    fn as_ref(&self) -> &[u8] {
        &self.0
    }
}

impl std::fmt::Debug for SharedBytes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("SharedBytes").field(&self.0.len()).finish()
    }
}

/// Decodes `bytes` whole. `extension` (no dot) helps the container probe.
/// Runs for a while on a long file: call it off the UI thread. Setting
/// `cancel` stops it at the next packet. A file that makes a parser panic
/// is [`ClipError::Corrupt`] (G-446).
pub fn decode_clip(
    bytes: Vec<u8>,
    extension: Option<&str>,
    cancel: &AtomicBool,
) -> Result<Clip, ClipError> {
    catch_unwind(AssertUnwindSafe(|| {
        decode(SharedBytes::new(bytes)?, extension, cancel)
    }))
    .unwrap_or(Err(ClipError::Corrupt))
}

pub(super) fn decode(
    bytes: SharedBytes,
    extension: Option<&str>,
    cancel: &AtomicBool,
) -> Result<Clip, ClipError> {
    let mut reader = Reader::open(bytes, extension)?;
    let mut out = Pcm::default();
    while let Some(packet) = reader.packet()? {
        if cancel.load(Ordering::Relaxed) {
            return Err(ClipError::Cancelled);
        }
        reader.decode(&packet, &mut out)?;
    }
    out.finish()
}

/// A packet of the clip's sound.
pub(super) struct SoundPacket {
    packet: Packet,
    /// The first frame of the clip it holds.
    pub(super) start: u64,
    frames: u64,
}

impl SoundPacket {
    /// The first frame after it.
    pub(super) fn end(&self) -> u64 {
        self.start.saturating_add(self.frames)
    }
}

/// The sound of a file, packet by packet from its start.
pub(super) struct Reader {
    format: Box<dyn FormatReader>,
    track: u32,
    time_base: Option<TimeBase>,
    rate: u32,
    decoder: Decoder,
    /// The timestamp of the first packet, and the frame the next one is at.
    first: Option<i64>,
    at: u64,
}

impl Reader {
    pub(super) fn open(bytes: SharedBytes, extension: Option<&str>) -> Result<Self, ClipError> {
        // One kind of reader: a file that is another kind further on kept
        // what it had.
        let mut probe = Probe::default();
        if webm::is_webm(bytes.as_ref()) {
            probe.register_format::<MkvReader<'_>>();
        } else if ogg::is_ogg(bytes.as_ref()) {
            probe.register_format::<OggReader<'_>>();
        } else if wav::is_wav(bytes.as_ref()) {
            probe.register_format::<WavReader<'_>>();
        } else {
            probe.register_format::<MpaReader<'_>>();
        }
        let stream = MediaSourceStream::new(
            Box::new(Cursor::new(bytes)),
            MediaSourceStreamOptions::default(),
        );
        let mut hint = Hint::new();
        if let Some(ext) = extension {
            hint.with_extension(ext);
        }
        let format = probe
            .probe(
                &hint,
                stream,
                FormatOptions::default(),
                MetadataOptions::default(),
            )
            .map_err(|_| ClipError::Unsupported)?;
        let (track, time_base, params) = format
            .default_track(TrackType::Audio)
            .and_then(|t| match &t.codec_params {
                Some(CodecParameters::Audio(p)) => Some((t.id, t.time_base, p.clone())),
                _ => None,
            })
            .ok_or(ClipError::Unsupported)?;
        Ok(Self {
            decoder: Decoder::new(&params)?,
            format,
            track,
            time_base,
            rate: match params.codec {
                CODEC_ID_OPUS => OPUS_RATE,
                _ => params.sample_rate.unwrap_or(0),
            },
            first: None,
            at: 0,
        })
    }

    /// The next packet of the sound; `None` at the end. A file cut short
    /// ends at the cut.
    pub(super) fn packet(&mut self) -> Result<Option<SoundPacket>, ClipError> {
        loop {
            let packet = match self.format.next_packet() {
                Ok(Some(p)) => p,
                Ok(None) | Err(SymError::IoError(_)) => return Ok(None),
                Err(_) => return Err(ClipError::Corrupt),
            };
            if packet.track_id != self.track {
                continue;
            }
            let trim = (packet.trim_start.get()).saturating_add(packet.trim_end.get());
            let frames = if matches!(self.decoder, Decoder::Opus { .. }) {
                let all = opus_pure::packet::samples_48k(&packet.data).unwrap_or(0) as u64;
                all.saturating_sub(trim)
            } else {
                self.frames(packet.dur.get())
            };
            let pts = packet.pts.get();
            let first = *self.first.get_or_insert(pts);
            // Some containers leave out how long a packet is.
            if frames == 0 && trim == 0 {
                let since = u64::try_from(pts.saturating_sub(first)).unwrap_or(0);
                self.at = self.at.max(self.frames(since));
            }
            let start = self.at;
            self.at = start.saturating_add(frames);
            return Ok(Some(SoundPacket {
                packet,
                start,
                frames,
            }));
        }
    }

    /// `ticks` of the track's time base, in frames.
    fn frames(&self, ticks: u64) -> u64 {
        let Some(base) = self.time_base else {
            return ticks;
        };
        let scale = u128::from(base.numer.get()) * u128::from(self.rate);
        let frames = u128::from(ticks).saturating_mul(scale) / u128::from(base.denom.get());
        u64::try_from(frames).unwrap_or(u64::MAX)
    }

    pub(super) fn decode(&mut self, packet: &SoundPacket, out: &mut Pcm) -> Result<(), ClipError> {
        self.decoder.decode(&packet.packet, out)
    }
}

/// Samples gathered so far, with the stream's shape once the first packet
/// names it.
#[derive(Default)]
pub(crate) struct Pcm {
    pub(crate) rate: u32,
    pub(crate) channels: u16,
    pub(crate) samples: Vec<i16>,
}

impl Pcm {
    fn shape(&mut self, rate: u32, channels: usize) -> Result<(), ClipError> {
        let channels = u16::try_from(channels).map_err(|_| ClipError::Unsupported)?;
        if channels == 0 || rate == 0 {
            return Err(ClipError::Corrupt);
        }
        if self.channels == 0 {
            self.rate = rate;
            self.channels = channels;
        } else if self.rate != rate || self.channels != channels {
            // A stream that changes shape midway: not something a message
            // clip does.
            return Err(ClipError::Unsupported);
        }
        Ok(())
    }

    /// Makes room for `more` samples: within the cap, growing by half at a
    /// time (never doubling past it), and failing rather than aborting
    /// when memory runs out.
    fn room(&mut self, more: usize) -> Result<(), ClipError> {
        let need = self.samples.len().saturating_add(more);
        if need > MAX_CLIP_SAMPLES {
            return Err(ClipError::TooLong);
        }
        let cap = self.samples.capacity();
        if need <= cap {
            return Ok(());
        }
        let target = cap
            .saturating_add(cap / 2)
            .max(FIRST_STEP)
            .clamp(need, MAX_CLIP_SAMPLES);
        self.samples
            .try_reserve_exact(target.saturating_sub(self.samples.len()))
            .map_err(|_| ClipError::TooLong)
    }

    fn finish(self) -> Result<Clip, ClipError> {
        if self.samples.is_empty() {
            return Err(ClipError::Corrupt);
        }
        Ok(Clip::new(self.rate, self.channels, self.samples))
    }
}

pub(crate) enum Decoder {
    Symphonia {
        decoder: Box<dyn AudioDecoder>,
        scratch: Vec<i16>,
    },
    Opus {
        decoder: Box<OpusDecoder>,
        channels: usize,
        scratch: Vec<i16>,
    },
}

impl Decoder {
    pub(crate) fn new(params: &AudioCodecParameters) -> Result<Self, ClipError> {
        if params.codec == CODEC_ID_OPUS {
            return Self::opus(params);
        }
        if params.codec == CODEC_ID_VORBIS
            && !vorbis::tables_fit(params.extra_data.as_deref().unwrap_or_default())
        {
            return Err(ClipError::Unsupported);
        }
        symphonia::default::get_codecs()
            .make_audio_decoder(params, &AudioDecoderOptions::default())
            .map(|decoder| Self::Symphonia {
                decoder,
                scratch: Vec::new(),
            })
            .map_err(|_| ClipError::Unsupported)
    }

    /// An Opus decoder from the stream's `OpusHead` (RFC 7845 section 5.1):
    /// the channel count and output gain. Surround (mapping family 1 and up)
    /// is not played.
    fn opus(params: &AudioCodecParameters) -> Result<Self, ClipError> {
        let head = params.extra_data.as_deref().unwrap_or_default();
        let channels = match head.get(..8) {
            Some(b"OpusHead") => head.get(9).copied(),
            _ => params
                .channels
                .as_ref()
                .and_then(|c| u8::try_from(c.count()).ok()),
        };
        let family = head.get(18).copied().unwrap_or(0);
        let channels = match (channels, family) {
            (Some(c @ 1..=2), 0) => usize::from(c),
            _ => return Err(ClipError::Unsupported),
        };
        let gain = match (head.get(16), head.get(17)) {
            (Some(&lo), Some(&hi)) => i32::from(i16::from_le_bytes([lo, hi])),
            _ => 0,
        };
        let mut decoder =
            OpusDecoder::new(OPUS_RATE as i32, channels).map_err(|_| ClipError::Unsupported)?;
        decoder.gain_q8 = gain;
        Ok(Self::Opus {
            decoder: Box::new(decoder),
            channels,
            scratch: vec![0; OPUS_MAX_FRAMES * channels],
        })
    }

    pub(crate) fn decode(&mut self, packet: &Packet, out: &mut Pcm) -> Result<(), ClipError> {
        match self {
            Self::Symphonia { decoder, scratch } => {
                let buf = match decoder.decode(packet) {
                    Ok(b) => b,
                    // One bad packet is skipped, as players do.
                    Err(SymError::DecodeError(_)) => return Ok(()),
                    Err(_) => return Err(ClipError::Corrupt),
                };
                let spec = buf.spec();
                out.shape(spec.rate(), spec.channels().count())?;
                out.room(buf.frames().saturating_mul(usize::from(out.channels)))?;
                buf.copy_to_vec_interleaved(scratch);
                out.samples.extend_from_slice(scratch);
                Ok(())
            }
            Self::Opus {
                decoder,
                channels,
                scratch,
            } => {
                out.shape(OPUS_RATE, *channels)?;
                let Ok(frames) = decoder.decode_s16(&packet.data, OPUS_MAX_FRAMES, scratch) else {
                    return Ok(());
                };
                // The container's trim: encoder delay at the start, padding
                // at the end (RFC 7845 section 4.2).
                let start = usize::try_from(packet.trim_start.get()).unwrap_or(usize::MAX);
                let end = usize::try_from(packet.trim_end.get()).unwrap_or(usize::MAX);
                let keep = frames.saturating_sub(start).saturating_sub(end);
                let from = start.min(frames) * *channels;
                let kept = scratch
                    .get(from..from + keep * *channels)
                    .ok_or(ClipError::Corrupt)?;
                out.room(kept.len())?;
                out.samples.extend_from_slice(kept);
                Ok(())
            }
        }
    }
}
