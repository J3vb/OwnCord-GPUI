//! The sound of a video, as the output callback of the clips plays it
//! ([`crate::clips::long`]): it lasts exactly as long as the video, with
//! silence where the file has none, so that its [`Playhead`] is the clock the
//! pictures go by.
//!
//! [`Playhead`]: crate::clips::Playhead

use std::sync::Arc;
use std::time::Duration;

use symphonia::core::audio::{Channels, layouts};
use symphonia::core::codecs::audio::AudioCodecParameters;
use symphonia::core::codecs::audio::well_known::{CODEC_ID_AAC, CODEC_ID_MP3, CODEC_ID_OPUS};
use symphonia::core::packet::Packet;
use symphonia::core::units;

use super::{SoundCodec, SoundFormat, Source as VideoSource, Unit, Units, Video, VideoError};
use crate::clips::ClipError;
use crate::clips::decode::{Decoder, Pcm};
use crate::clips::long::{Source, Stream};

/// The rate of silence.
const SILENT_RATE: u32 = 48_000;

/// The highest rate played.
const MAX_RATE: u32 = 192_000;

/// The most channels of a file that are mixed into two.
const MAX_CHANNELS: u16 = 8;

/// How many packets may go by before one gives sound.
const MAX_BLIND: usize = 100;

/// How long before a place decoding starts: a decoder needs the packets just
/// before the first one it is heard on.
const WARM: i64 = 200_000_000;

/// The sound of a video.
#[derive(Debug)]
pub(super) struct VideoSound {
    video: Arc<Video>,
    /// `None` when the video has no sound this client plays.
    format: Option<AudioCodecParameters>,
    rate: u32,
    channels: u16,
    frames: u64,
}

fn parameters(format: &SoundFormat) -> AudioCodecParameters {
    let mut parameters = AudioCodecParameters::new();
    parameters.for_codec(match format.codec {
        SoundCodec::Aac => CODEC_ID_AAC,
        SoundCodec::Mp3 => CODEC_ID_MP3,
        SoundCodec::Opus => CODEC_ID_OPUS,
    });
    if format.rate > 0 {
        parameters.with_sample_rate(format.rate);
    }
    parameters.with_channels(if format.channels == 1 {
        layouts::CHANNEL_LAYOUT_MONO
    } else {
        Channels::Discrete(format.channels)
    });
    if !format.setup.is_empty() {
        parameters.with_extra_data(format.setup.clone().into_boxed_slice());
    }
    parameters
}

impl VideoSound {
    pub(super) fn open(video: &Arc<Video>) -> Result<Self, VideoError> {
        let format = match &video.source {
            VideoSource::Mp4(mp4) => mp4.sound().map(parameters),
            VideoSource::Webm(webm) => webm.sound().cloned(),
        };
        let shape = match &format {
            Some(format) => shape(video, format)?,
            None => None,
        };
        let (rate, channels) = shape.unwrap_or((SILENT_RATE, 1));
        let length = video.length()?.as_nanos() * u128::from(rate) / 1_000_000_000;
        Ok(Self {
            video: Arc::clone(video),
            format: format.filter(|_| shape.is_some()),
            rate,
            channels: channels.min(2),
            frames: u64::try_from(length).unwrap_or(u64::MAX).max(1),
        })
    }

    /// Whether there is nothing to hear.
    pub(super) fn is_silent(&self) -> bool {
        self.format.is_none()
    }

    fn stream(&self, frame: u64) -> Result<Track, VideoError> {
        let time = u128::from(frame) * 1_000_000_000 / u128::from(self.rate);
        let time = i64::try_from(time).unwrap_or(i64::MAX);
        let read = match &self.format {
            Some(format) => {
                let units = self.video.sound(time.saturating_sub(WARM))?;
                Decoder::new(format).ok().map(|decoder| (units, decoder))
            }
            None => None,
        };
        Ok(Track {
            read,
            own: Pcm::default(),
            cursor: frame,
            next: None,
            gap: 0,
            ready: Vec::new(),
            rate: self.rate,
            channels: self.channels,
            frames: self.frames,
        })
    }
}

/// The rate and channels the sound decodes to; `None` when this client does
/// not play it.
fn shape(video: &Video, format: &AudioCodecParameters) -> Result<Option<(u32, u16)>, VideoError> {
    let Ok(mut decoder) = Decoder::new(format) else {
        return Ok(None);
    };
    let mut units = video.sound(0)?;
    let mut pcm = Pcm::default();
    for _ in 0..MAX_BLIND {
        let Some(unit) = units.next()? else {
            break;
        };
        if decoder.decode(&packet(&unit), &mut pcm).is_err() {
            return Ok(None);
        }
        if !pcm.samples.is_empty() {
            let fits = pcm.rate <= MAX_RATE && pcm.channels <= MAX_CHANNELS;
            return Ok(fits.then_some((pcm.rate, pcm.channels)));
        }
    }
    Ok(None)
}

fn packet(unit: &Unit) -> Packet {
    let none = units::Duration::new(0);
    let mut packet = Packet::new(0, units::Timestamp::new(0), none, unit.data.as_slice());
    packet.trim_start = units::Duration::new(unit.trim.0);
    packet.trim_end = units::Duration::new(unit.trim.1);
    packet
}

impl Source for VideoSound {
    fn rate(&self) -> u32 {
        self.rate
    }

    fn channels(&self) -> u16 {
        self.channels
    }

    fn frames(&self) -> u64 {
        self.frames
    }

    fn from(&self, frame: u64) -> Option<Box<dyn Stream>> {
        self.stream(frame).ok().map(|track| Box::new(track) as _)
    }
}

/// The sound from a frame on.
struct Track {
    /// `None` once the file has no more.
    read: Option<(Units, Decoder)>,
    /// What the decoder gave last.
    own: Pcm,
    /// The frame that is given next.
    cursor: u64,
    /// The frame the next packet should start at.
    next: Option<i64>,
    /// Frames of silence before what is ready.
    gap: u64,
    ready: Vec<i16>,
    rate: u32,
    channels: u16,
    frames: u64,
}

impl Track {
    /// Decodes the next packet that is heard at or after the cursor.
    fn decode(&mut self) {
        let Some((units, decoder)) = &mut self.read else {
            return;
        };
        let Ok(Some(unit)) = units.next() else {
            self.read = None;
            return;
        };
        self.own.samples.clear();
        // One that cannot be decoded is silent.
        if decoder.decode(&packet(&unit), &mut self.own).is_err()
            || self.own.rate != self.rate
            || self.own.channels == 0
        {
            return;
        }
        let own = usize::from(self.own.channels);
        let heard = i64::try_from(self.own.samples.len() / own).unwrap_or(i64::MAX);
        let start = i128::from(unit.time) * i128::from(self.rate) / 1_000_000_000;
        let start = i64::try_from(start).unwrap_or(i64::MAX);
        // Times are rounded in the file: packets that nearly touch do.
        let near = i64::from(self.rate / 40);
        let start = match self.next {
            Some(next) if (next - near..=next + near).contains(&start) => next,
            _ => start,
        };
        let end = start.saturating_add(heard);
        self.next = Some(end);
        let cursor = i64::try_from(self.cursor).unwrap_or(i64::MAX);
        if end <= cursor {
            return;
        }
        self.gap = u64::try_from(start.saturating_sub(cursor)).unwrap_or(0);
        let early = usize::try_from(cursor.saturating_sub(start)).unwrap_or(0);
        let frames = self.own.samples.chunks_exact(own).skip(early);
        self.ready.clear();
        match (self.own.channels, self.channels) {
            (own, wanted) if own == wanted => self.ready.extend(frames.flatten()),
            (_, 1) => self.ready.extend(frames.filter_map(|f| f.first())),
            _ => self.ready.extend(frames.flat_map(two)),
        }
    }
}

/// A frame for two ears, of one with more channels: the middle and the back
/// in both or on their side (ITU-R BS.775), without the lowest tones.
fn two(frame: &[i16]) -> [i16; 2] {
    let at = |ix: usize| frame.get(ix).copied().map_or(0., f32::from);
    // As AAC orders them: left, right, middle, low, back left, back right.
    let (middle, left, right) = match frame.len() {
        0 => return [0; 2],
        1 => return [frame.first().copied().unwrap_or(0); 2],
        2 => (0., 0., 0.),
        3 => (at(2), 0., 0.),
        4 => (at(2), at(3) / 2., at(3) / 2.),
        5 => (at(2), at(3), at(4)),
        6 | 7 => (at(2), at(4), at(5)),
        _ => (at(2), at(4) + at(6), at(5) + at(7)),
    };
    let side = |front: f32, back: f32| {
        let sum = front + std::f32::consts::FRAC_1_SQRT_2 * (middle + back);
        // Loud on all channels at once stays within what fits.
        (sum / if frame.len() > 2 { 1.7 } else { 1. }) as i16
    };
    [side(at(0), left), side(at(1), right)]
}

impl Stream for Track {
    fn read(&mut self, pcm: &mut Pcm) -> Result<bool, ClipError> {
        let left = self.frames.saturating_sub(self.cursor);
        if left == 0 {
            return Ok(false);
        }
        while self.gap == 0 && self.ready.is_empty() && self.read.is_some() {
            self.decode();
        }
        if self.gap == 0 && self.ready.is_empty() {
            self.gap = left;
        }
        let channels = usize::from(self.channels);
        let frames = if self.gap > 0 {
            let some = self.gap.min(left).min(u64::from(self.rate / 10).max(1));
            pcm.samples.resize(some as usize * channels, 0);
            self.gap -= some;
            some
        } else {
            std::mem::swap(&mut pcm.samples, &mut self.ready);
            let most = usize::try_from(left).unwrap_or(usize::MAX);
            pcm.samples.truncate(most.saturating_mul(channels));
            (pcm.samples.len() / channels) as u64
        };
        self.cursor += frames;
        Ok(true)
    }
}

/// How long the sound lasts, for a playhead over it.
impl VideoSound {
    pub(super) fn length(&self) -> Duration {
        Duration::from_secs_f64(self.frames as f64 / f64::from(self.rate))
    }
}
