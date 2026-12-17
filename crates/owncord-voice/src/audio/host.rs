//! The cpal audio host (WASAPI on Windows; PulseAudio protocol with ALSA
//! as the fallback on Linux).
//!
//! Ported from J3vb/OwnCord `Client/src-tauri/src/native_voice/stream_format.rs`
//! and the stream-opening parts of `playout.rs` and `capture.rs`
//! (AGPL-3.0): the same format choice at 48 kHz, the same device order and
//! the same monitor-source filter. Every sample format is converted to f32
//! at the callback edge into a buffer allocated when the stream is built.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{
    BufferSize, ChannelCount, FromSample, Sample, SampleFormat, SampleRate, SizedSample,
    StreamConfig, SupportedStreamConfigRange,
};
use owncord_voice_api::{DeviceId, DeviceInfo, DeviceKind};

use super::backend::{Backend, BackendError, Direction, InputCallback, OpenStream, OutputCallback};
use super::frames::{FRAME, MIX_FRAMES, OPEN_TIMEOUT, PERIOD_FRAMES, SAMPLE_RATE};

/// The formats a stream converts from, best first: every PCM format cpal
/// builds a stream in, but 64-bit.
const FORMATS: [SampleFormat; 9] = [
    SampleFormat::F32,
    SampleFormat::I16,
    SampleFormat::I32,
    SampleFormat::U16,
    SampleFormat::I24,
    SampleFormat::U24,
    SampleFormat::U32,
    SampleFormat::I8,
    SampleFormat::U8,
];

/// `$build::<T>(..)` with `T` the sample type of `$format`.
macro_rules! typed {
    ($format:expr, $build:ident($($arg:expr),* $(,)?)) => {
        match $format {
            SampleFormat::I16 => $build::<i16>($($arg),*),
            SampleFormat::I32 => $build::<i32>($($arg),*),
            SampleFormat::U16 => $build::<u16>($($arg),*),
            SampleFormat::I24 => $build::<cpal::I24>($($arg),*),
            SampleFormat::U24 => $build::<cpal::U24>($($arg),*),
            SampleFormat::U32 => $build::<u32>($($arg),*),
            SampleFormat::I8 => $build::<i8>($($arg),*),
            SampleFormat::U8 => $build::<u8>($($arg),*),
            _ => $build::<f32>($($arg),*),
        }
    };
}

/// The config to open at `want_rate`: on `want_channels` (the device's
/// default count) the best of [`FORMATS`] any range covers it in; only when
/// no such range has that count, the best format on the first count that
/// does. `None` when no range covers `want_rate` in one of [`FORMATS`].
pub(crate) fn pick_config(
    supported: impl Iterator<Item = SupportedStreamConfigRange>,
    want_rate: SampleRate,
    want_channels: Option<ChannelCount>,
) -> Option<(StreamConfig, SampleFormat)> {
    supported
        .filter(|r| r.min_sample_rate() <= want_rate && want_rate <= r.max_sample_rate())
        .filter_map(|r| Some((FORMATS.iter().position(|f| *f == r.sample_format())?, r)))
        .min_by_key(|(rank, r)| (Some(r.channels()) != want_channels, *rank))
        .map(|(_, r)| {
            let config = StreamConfig {
                channels: r.channels(),
                sample_rate: want_rate,
                buffer_size: BufferSize::Default,
            };
            (config, r.sample_format())
        })
}

/// A PulseAudio monitor source is the loopback of what a sink plays, not a
/// microphone; the list leaves it out.
fn is_monitor(id: &cpal::DeviceId) -> bool {
    id.id().ends_with(".monitor")
}

fn err(what: &str, e: impl std::fmt::Display) -> BackendError {
    BackendError(format!("{what}: {e}"))
}

/// cpal's preferred host that is up.
pub(crate) struct CpalHost {
    host: cpal::Host,
}

impl CpalHost {
    pub(crate) fn new() -> Self {
        Self {
            host: cpal::default_host(),
        }
    }

    /// The devices of `direction` with cpal handles, the default first.
    fn devices(
        &self,
        direction: Direction,
    ) -> Result<Vec<(DeviceInfo, cpal::Device)>, BackendError> {
        let (kind, default, all) = match direction {
            Direction::Input => (
                DeviceKind::AudioInput,
                self.host.default_input_device(),
                self.host
                    .input_devices()
                    .map_err(|e| err("listing inputs", e))?
                    .collect::<Vec<_>>(),
            ),
            Direction::Output => (
                DeviceKind::AudioOutput,
                self.host.default_output_device(),
                self.host
                    .output_devices()
                    .map_err(|e| err("listing outputs", e))?
                    .collect::<Vec<_>>(),
            ),
        };
        let mut listed: Vec<(DeviceInfo, cpal::Device)> = Vec::new();
        let default_count = usize::from(default.is_some());
        for (n, device) in default.into_iter().chain(all).enumerate() {
            let Ok(id) = device.id() else {
                continue;
            };
            if direction == Direction::Input && is_monitor(&id) {
                continue;
            }
            let id = DeviceId(Arc::from(id.to_string()));
            if listed.iter().any(|(l, _)| l.id == id) {
                continue;
            }
            let name = device
                .description()
                .map(|d| Arc::<str>::from(d.name()))
                .unwrap_or_else(|_| id.0.clone());
            listed.push((
                DeviceInfo {
                    id,
                    name,
                    kind,
                    is_default: n < default_count,
                },
                device,
            ));
        }
        Ok(listed)
    }

    fn find(&self, direction: Direction, id: &DeviceId) -> Result<cpal::Device, BackendError> {
        self.devices(direction)?
            .into_iter()
            .find(|(info, _)| info.id == *id)
            .map(|(_, d)| d)
            .ok_or_else(|| BackendError("device not listed".into()))
    }
}

impl Backend for CpalHost {
    fn list(&mut self, direction: Direction) -> Result<Vec<DeviceInfo>, BackendError> {
        Ok(self
            .devices(direction)?
            .into_iter()
            .map(|(i, _)| i)
            .collect())
    }

    fn open_input(
        &mut self,
        id: &DeviceId,
        data: InputCallback,
        failed: Arc<AtomicBool>,
    ) -> Result<OpenStream, BackendError> {
        let device = self.find(Direction::Input, id)?;
        let supported = device
            .supported_input_configs()
            .map_err(|e| err("input configs", e))?;
        let channels = device.default_input_config().ok().map(|c| c.channels());
        let (config, format) = pick_config(supported, SAMPLE_RATE, channels)
            .ok_or_else(|| BackendError("no 48 kHz input format".into()))?;
        // Shared by the two build attempts; the stream that runs takes it.
        let slot: CallbackSlot<InputCallback> = Arc::new(Mutex::new(Some(data)));
        let build = |buffer_size| {
            let config = StreamConfig {
                buffer_size,
                ..config
            };
            typed!(
                format,
                build_input(&device, config, slot.clone(), failed.clone())
            )
        };
        let frame = u32::try_from(FRAME).unwrap_or(480);
        let stream = build(BufferSize::Fixed(frame)).or_else(|_| build(BufferSize::Default))?;
        stream.play().map_err(|e| err("starting capture", e))?;
        Ok(Box::new(stream))
    }

    fn open_output(
        &mut self,
        id: &DeviceId,
        data: OutputCallback,
        failed: Arc<AtomicBool>,
    ) -> Result<OpenStream, BackendError> {
        let device = self.find(Direction::Output, id)?;
        let supported = device
            .supported_output_configs()
            .map_err(|e| err("output configs", e))?;
        let channels = device.default_output_config().ok().map(|c| c.channels());
        let (config, format) = pick_config(supported, SAMPLE_RATE, channels)
            .ok_or_else(|| BackendError("no 48 kHz output format".into()))?;
        let slot: CallbackSlot<OutputCallback> = Arc::new(Mutex::new(Some(data)));
        let build = |buffer_size| {
            let config = StreamConfig {
                buffer_size,
                ..config
            };
            typed!(
                format,
                build_output(&device, config, slot.clone(), failed.clone())
            )
        };
        let stream =
            build(BufferSize::Fixed(PERIOD_FRAMES)).or_else(|_| build(BufferSize::Default))?;
        stream.play().map_err(|e| err("starting playout", e))?;
        Ok(Box::new(stream))
    }
}

/// A callback waiting for the stream that will run it. A failed build
/// leaves it in place for the next attempt; the running stream's data
/// closure takes it out on its first call (one uncontended lock, never
/// taken again).
type CallbackSlot<C> = Arc<Mutex<Option<C>>>;

fn take<C>(slot: &CallbackSlot<C>) -> Option<C> {
    slot.lock().unwrap_or_else(PoisonError::into_inner).take()
}

fn build_input<T>(
    device: &cpal::Device,
    config: StreamConfig,
    slot: CallbackSlot<InputCallback>,
    failed: Arc<AtomicBool>,
) -> Result<cpal::Stream, BackendError>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let channels = usize::from(config.channels.max(1));
    let mut callback: Option<InputCallback> = None;
    let mut scratch = vec![0.0_f32; MIX_FRAMES * channels];
    device
        .build_input_stream::<T, _, _>(
            config,
            move |data: &[T], _| {
                if callback.is_none() {
                    callback = take(&slot);
                }
                let Some(callback) = callback.as_mut() else {
                    return;
                };
                for chunk in data.chunks(scratch.len()) {
                    let Some(buf) = scratch.get_mut(..chunk.len()) else {
                        return;
                    };
                    for (o, s) in buf.iter_mut().zip(chunk) {
                        *o = s.to_sample::<f32>();
                    }
                    callback(buf, channels);
                }
            },
            move |e| {
                tracing::warn!(target: "owncord_voice", error = %e, "capture stream error");
                failed.store(true, Ordering::Release);
            },
            Some(OPEN_TIMEOUT),
        )
        .map_err(|e| err("opening capture", e))
}

fn build_output<T>(
    device: &cpal::Device,
    config: StreamConfig,
    slot: CallbackSlot<OutputCallback>,
    failed: Arc<AtomicBool>,
) -> Result<cpal::Stream, BackendError>
where
    T: SizedSample + FromSample<f32>,
{
    let channels = usize::from(config.channels.max(1));
    let mut callback: Option<OutputCallback> = None;
    let mut mixed = vec![0.0_f32; MIX_FRAMES * channels];
    device
        .build_output_stream::<T, _, _>(
            config,
            move |out: &mut [T], _| {
                if callback.is_none() {
                    callback = take(&slot);
                }
                let Some(callback) = callback.as_mut() else {
                    return;
                };
                for out in out.chunks_mut(mixed.len()) {
                    let Some(buf) = mixed.get_mut(..out.len()) else {
                        return;
                    };
                    callback(buf, channels);
                    for (o, s) in out.iter_mut().zip(buf.iter()) {
                        *o = s.to_sample::<T>();
                    }
                }
            },
            move |e| {
                tracing::warn!(target: "owncord_voice", error = %e, "playout stream error");
                failed.store(true, Ordering::Release);
            },
            Some(OPEN_TIMEOUT),
        )
        .map_err(|e| err("opening playout", e))
}

#[cfg(test)]
mod tests {
    use super::*;
    use cpal::SupportedBufferSize;

    fn range(
        format: SampleFormat,
        channels: ChannelCount,
        min: SampleRate,
        max: SampleRate,
    ) -> SupportedStreamConfigRange {
        SupportedStreamConfigRange::new(channels, min, max, SupportedBufferSize::Unknown, format)
    }

    fn picked(
        ranges: Vec<SupportedStreamConfigRange>,
        want_channels: Option<ChannelCount>,
    ) -> Option<(ChannelCount, SampleFormat)> {
        pick_config(ranges.into_iter(), 48_000, want_channels).map(|(config, format)| {
            assert_eq!(config.sample_rate, 48_000);
            (config.channels, format)
        })
    }

    #[test]
    fn prefers_f32_then_i16_at_48k() {
        let ranges = vec![
            range(SampleFormat::I16, 2, 8_000, 192_000),
            range(SampleFormat::F32, 2, 8_000, 192_000),
        ];
        assert_eq!(picked(ranges, Some(2)), Some((2, SampleFormat::F32)));
        let ranges = vec![
            range(SampleFormat::I32, 2, 44_100, 44_100),
            range(SampleFormat::I16, 2, 48_000, 48_000),
        ];
        assert_eq!(picked(ranges, Some(2)), Some((2, SampleFormat::I16)));
    }

    #[test]
    fn none_without_48k() {
        let ranges = vec![range(SampleFormat::F32, 2, 44_100, 44_100)];
        assert_eq!(picked(ranges, Some(2)), None);
    }

    #[test]
    fn the_default_channel_count_outranks_the_format() {
        let ranges = vec![
            range(SampleFormat::I16, 2, 48_000, 48_000),
            range(SampleFormat::F32, 1, 48_000, 48_000),
        ];
        assert_eq!(picked(ranges, Some(2)), Some((2, SampleFormat::I16)));
    }
}
