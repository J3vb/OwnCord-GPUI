//! Which format a cpal stream opens in.
//!
//! Ported from J3vb/OwnCord `Client/src-tauri/src/native_voice/stream_format.rs`
//! (AGPL-3.0). Playout opens at 48 kHz; capture opens at the device's own rate
//! (48 kHz when offered) and is resampled off the callback (`resample.rs`).

use cpal::{
    BufferSize, ChannelCount, SampleFormat, SampleRate, StreamConfig, SupportedStreamConfigRange,
};

use super::frames::SAMPLE_RATE;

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
    fn the_default_channel_count_outranks_the_format() {
        let ranges = vec![
            range(SampleFormat::I16, 2, 48_000, 48_000),
            range(SampleFormat::F32, 1, 48_000, 48_000),
        ];
        assert_eq!(picked(ranges, Some(2)), Some((2, SampleFormat::I16)));
    }
}
