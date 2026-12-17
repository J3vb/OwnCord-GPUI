//! The cpal audio host (WASAPI on Windows; PulseAudio protocol with ALSA
//! as the fallback on Linux).
//!
//! Ported from J3vb/OwnCord `Client/src-tauri/src/native_voice/stream_format.rs`
//! and the stream-opening parts of `playout.rs` and `capture.rs`
//! (AGPL-3.0): the same format choice, the same device order and the same
//! monitor-source filter. Playout opens at 48 kHz; capture opens at the
//! device's own rate (48 kHz when offered) and is resampled off the
//! callback (`resample.rs`). Every sample format is converted to f32 at the
//! callback edge into a buffer allocated when the stream is built.

use std::sync::{Arc, Mutex, PoisonError};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{
    BufferSize, ChannelCount, ErrorKind, FromSample, Sample, SampleFormat, SampleRate, SizedSample,
    StreamConfig, SupportedStreamConfigRange,
};
use owncord_voice_api::{DeviceId, DeviceInfo, DeviceKind};

use super::backend::{
    Backend, BackendError, Direction, Fault, InputCallback, InputFactory, OpenStream,
    OutputCallback, StreamHealth,
};
use super::frames::{MIX_FRAMES, OPEN_TIMEOUT, PERIOD_FRAMES, SAMPLE_RATE};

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

/// The capture config: 48 kHz when any range offers it, else the device's
/// default rate, else the highest rate of the first range that has a usable
/// format. The capture path resamples whatever it gets to 48 kHz.
pub(crate) fn pick_capture_config(
    supported: &[SupportedStreamConfigRange],
    native: Option<SampleRate>,
    want_channels: Option<ChannelCount>,
) -> Option<(StreamConfig, SampleFormat)> {
    [SAMPLE_RATE]
        .into_iter()
        .chain(native)
        .chain(
            supported
                .iter()
                .map(SupportedStreamConfigRange::max_sample_rate),
        )
        .find_map(|rate| pick_config(supported.iter().cloned(), rate, want_channels))
}

/// What a cpal stream error means. Underruns, overruns, a refused realtime
/// priority and a device format change leave the stream running; the rest
/// end it. Kinds cpal adds later count as ending it, so the stream is
/// reopened rather than left silent.
pub(crate) fn classify(kind: ErrorKind) -> Fault {
    match kind {
        ErrorKind::Xrun | ErrorKind::RealtimeDenied | ErrorKind::DeviceChanged => Fault::Glitch,
        _ => Fault::Fatal,
    }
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
        data: InputFactory<'_>,
        health: Arc<StreamHealth>,
    ) -> Result<OpenStream, BackendError> {
        let device = self.find(Direction::Input, id)?;
        let supported: Vec<_> = device
            .supported_input_configs()
            .map_err(|e| err("input configs", e))?
            .collect();
        let default = device.default_input_config().ok();
        let (config, format) = pick_capture_config(
            &supported,
            default
                .as_ref()
                .map(cpal::SupportedStreamConfig::sample_rate),
            default.as_ref().map(cpal::SupportedStreamConfig::channels),
        )
        .ok_or_else(|| BackendError("no usable input format".into()))?;
        let data = data(config.sample_rate)?;
        // Shared by the two build attempts; the stream that runs takes it.
        let slot: CallbackSlot<InputCallback> = Arc::new(Mutex::new(Some(data)));
        let build = |buffer_size| {
            let config = StreamConfig {
                buffer_size,
                ..config
            };
            typed!(
                format,
                build_input(&device, config, slot.clone(), health.clone())
            )
        };
        // 10 ms at the stream's rate.
        let frame = config.sample_rate / 100;
        let stream = build(BufferSize::Fixed(frame)).or_else(|_| build(BufferSize::Default))?;
        stream.play().map_err(|e| err("starting capture", e))?;
        Ok(Box::new(stream))
    }

    fn open_output(
        &mut self,
        id: &DeviceId,
        data: OutputCallback,
        health: Arc<StreamHealth>,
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
                build_output(&device, config, slot.clone(), health.clone())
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
    health: Arc<StreamHealth>,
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
            move |e: cpal::Error| health.report(classify(e.kind())),
            Some(OPEN_TIMEOUT),
        )
        .map_err(|e| err("opening capture", e))
}

fn build_output<T>(
    device: &cpal::Device,
    config: StreamConfig,
    slot: CallbackSlot<OutputCallback>,
    health: Arc<StreamHealth>,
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
            move |e: cpal::Error| health.report(classify(e.kind())),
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
    fn capture_prefers_48k_then_the_native_rate() {
        let ranges = vec![
            range(SampleFormat::F32, 2, 44_100, 44_100),
            range(SampleFormat::I16, 1, 16_000, 48_000),
        ];
        let (config, format) = pick_capture_config(&ranges, Some(44_100), Some(2)).unwrap();
        assert_eq!((config.sample_rate, format), (48_000, SampleFormat::I16));
        let ranges = vec![range(SampleFormat::F32, 2, 44_100, 44_100)];
        let (config, _) = pick_capture_config(&ranges, Some(44_100), Some(2)).unwrap();
        assert_eq!(config.sample_rate, 44_100);
        let ranges = vec![range(SampleFormat::I16, 1, 16_000, 16_000)];
        let (config, _) = pick_capture_config(&ranges, None, None).unwrap();
        assert_eq!(config.sample_rate, 16_000);
    }

    #[test]
    fn an_xrun_is_a_glitch_and_a_lost_device_ends_the_stream() {
        let health = StreamHealth::default();
        health.report(classify(ErrorKind::Xrun));
        health.report(classify(ErrorKind::RealtimeDenied));
        health.report(classify(ErrorKind::DeviceChanged));
        assert!(!health.failed());
        assert_eq!(health.glitches(), 3);
        health.report(classify(ErrorKind::DeviceNotAvailable));
        assert!(health.failed());
        for kind in [
            ErrorKind::StreamInvalidated,
            ErrorKind::HostUnavailable,
            ErrorKind::BackendError,
            ErrorKind::Other,
        ] {
            assert_eq!(classify(kind), Fault::Fatal, "{kind:?}");
        }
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
