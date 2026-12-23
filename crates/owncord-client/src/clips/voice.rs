//! What a voice message says about itself before its file is there (UI-102):
//! its length, and how loud it is over that length. The rules are those of
//! J3vb/OwnCord (AGPL-3.0) `Client/src/features/voice-messages/waveform.ts`
//! and `player.ts`.

use std::time::Duration;

use base64::Engine as _;
use base64::prelude::BASE64_URL_SAFE_NO_PAD;

use crate::types::Attachment;

/// The bars a voice message is drawn with.
pub const BARS: usize = 64;

/// The most bytes a waveform has.
const MAX_WAVEFORM: usize = 256;

/// The length and loudness of a voice message.
#[derive(Debug, Clone, PartialEq)]
pub struct VoiceClip {
    /// How long it plays, as its sender measured it.
    pub length: Duration,
    /// [`BARS`] levels, 0 to 1.
    pub bars: Vec<f32>,
}

/// `a` as a voice message, whatever type the server found in its bytes;
/// `None` for any other file.
pub fn voice_clip(a: &Attachment) -> Option<VoiceClip> {
    let length = a.duration_ms.filter(|ms| *ms > 0)?;
    let text = a.waveform.as_deref()?;
    // Four letters hold three bytes.
    if text.len() > MAX_WAVEFORM.div_ceil(3) * 4 {
        return None;
    }
    let bytes = BASE64_URL_SAFE_NO_PAD.decode(text).ok()?;
    if bytes.is_empty() || bytes.len() > MAX_WAVEFORM {
        return None;
    }
    let levels: Vec<f32> = bytes.iter().map(|b| f32::from(*b) / 255.).collect();
    Some(VoiceClip {
        length: Duration::from_millis(length.into()),
        bars: loudest(&levels, BARS),
    })
}

/// The loudest value in each of `bars` equal slices of `values`; a short
/// input is stretched, so that every bar has a value.
pub(crate) fn loudest(values: &[f32], bars: usize) -> Vec<f32> {
    let n = values.len();
    (0..bars)
        .map(|i| {
            let start = (i * n / bars).min(n.saturating_sub(1));
            let end = ((i + 1) * n / bars).max(start + 1).min(n);
            values
                .get(start..end)
                .map_or(0., |slice| slice.iter().fold(0_f32, |top, v| top.max(*v)))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(duration_ms: Option<u32>, waveform: Option<&str>) -> Attachment {
        Attachment {
            id: "a".into(),
            filename: "voice-message.webm".into(),
            size: 9,
            mime_type: Some("video/webm".into()),
            url: None,
            width: None,
            height: None,
            duration_ms,
            waveform: waveform.map(str::to_owned),
        }
    }

    #[test]
    fn only_a_length_with_a_waveform_that_reads_makes_a_voice_message() {
        // "_wA" is ff 00.
        let clip = voice_clip(&file(Some(1_500), Some("_wA"))).unwrap();
        assert_eq!(clip.length, Duration::from_millis(1_500));
        assert_eq!(clip.bars.len(), BARS);
        assert_eq!((clip.bars[0], clip.bars[31]), (1., 1.));
        assert_eq!((clip.bars[32], clip.bars[63]), (0., 0.));
        let long = "A".repeat(343);
        for (length, waveform) in [
            (None, Some("_wA")),
            (Some(0), Some("_wA")),
            (Some(9), None),
            (Some(9), Some("")),
            (Some(9), Some("/wA=")),
            (Some(9), Some(long.as_str())),
        ] {
            assert_eq!(voice_clip(&file(length, waveform)), None, "{waveform:?}");
        }
    }

    #[test]
    fn a_bar_is_the_loudest_of_its_slice() {
        assert_eq!(loudest(&[0.1, 0.9, 0.2, 0.3], 2), [0.9, 0.3]);
        assert_eq!(loudest(&[0.5], 3), [0.5, 0.5, 0.5]);
        assert_eq!(loudest(&[], 2), [0., 0.]);
    }
}
