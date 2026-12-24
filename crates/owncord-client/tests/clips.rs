//! Audio clips (D-156): decoding and the output callback.

use std::sync::Arc;
use std::time::Duration;

use opus_pure::{Application, OggOpusWriter, OpusEncoder, OpusHead};
use std::sync::atomic::AtomicBool;

use owncord_client::clips::{
    Clip, ClipError, Fill, MAX_CLIP_SAMPLES, OUT_RATE, Playhead, Sound, decode_clip, extension,
    fill,
};

fn decode_clip_(bytes: Vec<u8>, ext: Option<&str>) -> Result<Clip, ClipError> {
    decode_clip(bytes, ext, &AtomicBool::new(false))
}

fn sine(rate: u32, channels: u16, frames: usize) -> Vec<i16> {
    (0..frames)
        .flat_map(|i| {
            let v = ((i as f64 * 440. * std::f64::consts::TAU / f64::from(rate)).sin() * 12_000.)
                as i16;
            std::iter::repeat_n(v, usize::from(channels))
        })
        .collect()
}

fn wav(rate: u32, channels: u16, samples: &[i16]) -> Vec<u8> {
    let data = (samples.len() * 2) as u32;
    let mut b = Vec::new();
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + data).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&channels.to_le_bytes());
    b.extend_from_slice(&rate.to_le_bytes());
    b.extend_from_slice(&(rate * u32::from(channels) * 2).to_le_bytes());
    b.extend_from_slice(&(channels * 2).to_le_bytes());
    b.extend_from_slice(&16u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&data.to_le_bytes());
    for s in samples {
        b.extend_from_slice(&s.to_le_bytes());
    }
    b
}

fn ogg_opus(channels: usize, frames: usize) -> opus_pure::Result<Vec<u8>> {
    let mut enc = OpusEncoder::new(48_000, channels, Application::Audio)?;
    let head = OpusHead::for_encoder(&enc, 48_000);
    let mut w = OggOpusWriter::new(Vec::new(), head)?;
    let pcm = sine(48_000, channels as u16, frames);
    let mut packet = vec![0u8; 4_000];
    for chunk in pcm.chunks(960 * channels) {
        let mut frame = chunk.to_vec();
        frame.resize(960 * channels, 0);
        let n = enc.encode_s16(&frame, 960, &mut packet)?;
        w.write_packet(&packet[..n])?;
    }
    w.finish()
}

#[test]
fn a_wav_decodes_to_its_samples() {
    let samples = sine(22_050, 2, 2_205);
    let clip = decode_clip_(wav(22_050, 2, &samples), Some("wav")).unwrap();
    assert_eq!((clip.rate(), clip.channels()), (22_050, 2));
    assert_eq!(clip.samples(), samples.as_slice());
    assert_eq!(clip.duration(), Duration::from_millis(100));
}

/// A voice message: Ogg Opus, which symphonia does not decode, comes back
/// at 48 kHz with the encoder delay trimmed off.
#[test]
fn an_ogg_opus_voice_message_decodes_at_48_khz() {
    let clip = decode_clip_(ogg_opus(1, 48_000).unwrap(), Some("ogg")).unwrap();
    assert_eq!((clip.rate(), clip.channels()), (48_000, 1));
    let frames = clip.frames();
    assert!((47_000..=48_000).contains(&frames), "{frames} frames");
    let loud = clip.samples().iter().any(|s| s.unsigned_abs() > 4_000);
    assert!(loud, "the tone came through");
}

#[test]
fn what_is_not_a_clip_is_refused() {
    assert_eq!(
        decode_clip_(b"not a sound file at all".to_vec(), Some("mp3")),
        Err(ClipError::Unsupported)
    );
    assert_eq!(decode_clip_(Vec::new(), None), Err(ClipError::Unsupported));
    let header_only = wav(8_000, 1, &[]);
    assert!(decode_clip_(header_only, Some("wav")).is_err());
}

#[test]
fn the_extension_is_a_short_lowercase_hint() {
    assert_eq!(extension("Take 3.OGG").as_deref(), Some("ogg"));
    assert_eq!(extension("noext"), None);
    assert_eq!(extension("a.longextension"), None);
}

fn run(clip: &Arc<Clip>, head: &Arc<Playhead>, frames: usize, channels: usize) -> Vec<f32> {
    let mut f = fill(Arc::clone(clip), Arc::clone(head));
    let mut out = vec![1.; frames * channels];
    f(&mut out, channels);
    out
}

#[test]
fn a_paused_clip_is_silent_and_holds_its_place() {
    let clip = Arc::new(Clip::new(48_000, 1, vec![1_000; 480]));
    let head = Arc::new(Playhead::new(&clip));
    let out = run(&clip, &head, 100, 2);
    assert!(out.iter().all(|s| *s == 0.));
    assert_eq!(head.position(), Duration::ZERO);
}

#[test]
fn half_rate_audio_is_stretched_to_the_output_rate() {
    // 24 kHz: each source frame lasts two output frames, midway values
    // interpolated.
    let clip = Arc::new(Clip::new(24_000, 1, vec![0, 3_276, 6_552, 9_828]));
    let head = Arc::new(Playhead::new(&clip));
    head.play();
    let out = run(&clip, &head, 6, 1);
    let want = [0., 0.05, 0.1, 0.15, 0.2, 0.25];
    for (got, want) in out.iter().zip(want) {
        assert!((got - want).abs() < 0.001, "{out:?}");
    }
    assert_eq!(head.position(), Duration::from_micros(125));
    assert_eq!(OUT_RATE, 48_000);
}

#[test]
fn mono_fills_both_sides_and_stereo_folds_for_a_mono_device() {
    let mono = Arc::new(Clip::new(48_000, 1, vec![16_384; 4]));
    let head = Arc::new(Playhead::new(&mono));
    head.play();
    assert_eq!(run(&mono, &head, 2, 2), vec![0.5; 4]);

    let stereo = Arc::new(Clip::new(48_000, 2, vec![16_384, 0, 16_384, 0]));
    let head = Arc::new(Playhead::new(&stereo));
    head.play();
    assert_eq!(run(&stereo, &head, 2, 1), vec![0.25; 2]);
}

#[test]
fn the_end_pauses_and_play_starts_over() {
    let clip = Arc::new(Clip::new(48_000, 1, vec![8_192; 10]));
    let head = Arc::new(Playhead::new(&clip));
    head.play();
    let mut f = fill(Arc::clone(&clip), Arc::clone(&head));
    let mut out = vec![1.; 16];
    f(&mut out, 1);
    assert!(out[..10].iter().all(|s| *s == 0.25));
    assert!(out[10..].iter().all(|s| *s == 0.));
    assert!(!head.is_playing());
    assert!((head.fraction() - 1.).abs() < f32::EPSILON);

    head.play();
    let mut out = vec![0.; 4];
    f(&mut out, 1);
    assert_eq!(out, vec![0.25; 4]);
    assert!(head.position() < Duration::from_millis(1));
}

#[test]
fn a_seek_lands_on_the_next_fill_and_mute_silences() {
    let samples: Vec<i16> = (0..100).map(|i| i * 100).collect();
    let clip = Arc::new(Clip::new(48_000, 1, samples));
    let head = Arc::new(Playhead::new(&clip));
    head.play();
    let mut f = fill(Arc::clone(&clip), Arc::clone(&head));
    head.seek_to(0.5);
    assert!(
        (head.fraction() - 0.5).abs() < f32::EPSILON,
        "shown at once"
    );
    let mut out = vec![0.; 1];
    f(&mut out, 1);
    assert!((out[0] - 5_000. / 32_768.).abs() < 1e-6);

    head.set_volume(0.5);
    f(&mut out, 1);
    assert!((out[0] - 2_550. / 32_768.).abs() < 1e-6, "{out:?}");
    head.set_volume(1.);

    head.set_muted(true);
    let mut out = vec![1.; 4];
    f(&mut out, 1);
    assert!(out.iter().all(|s| *s == 0.));
    assert!(head.is_playing(), "muted still plays on");
}

/// A header no real file has (65,535 channels) makes the WAV reader's
/// arithmetic overflow; the clip fails instead of taking the app down.
#[test]
fn a_malformed_header_is_a_corrupt_clip_not_a_crash() {
    let mut bytes = wav(8_000, 1, &[0; 16]);
    bytes[22..24].copy_from_slice(&u16::MAX.to_le_bytes());
    assert_eq!(decode_clip_(bytes, Some("wav")), Err(ClipError::Corrupt));
}

#[test]
fn a_cancelled_decode_stops() {
    let samples = sine(8_000, 1, 8_000);
    assert_eq!(
        decode_clip(wav(8_000, 1, &samples), Some("wav"), &AtomicBool::new(true)),
        Err(ClipError::Cancelled)
    );
}

#[test]
fn play_after_a_seek_to_the_end_starts_over() {
    let clip = Arc::new(Clip::new(48_000, 1, vec![8_192; 10]));
    let head = Arc::new(Playhead::new(&clip));
    head.seek_to(1.);
    head.play();
    let mut f = fill(Arc::clone(&clip), Arc::clone(&head));
    let mut out = vec![0.; 4];
    f(&mut out, 1);
    assert_eq!(out, vec![0.25; 4]);
    assert!(head.is_playing());
}

/// The output closed and opened again (a new callback for the same
/// playhead) goes on from where it was.
#[test]
fn a_reopened_output_goes_on_from_where_it_was() {
    let samples: Vec<i16> = (0..100).map(|i| i * 100).collect();
    let clip = Arc::new(Clip::new(48_000, 1, samples));
    let head = Arc::new(Playhead::new(&clip));
    head.play();
    let mut first = fill(Arc::clone(&clip), Arc::clone(&head));
    let mut out = vec![0.; 40];
    first(&mut out, 1);
    drop(first);
    let mut again = fill(Arc::clone(&clip), Arc::clone(&head));
    let mut out = vec![0.; 1];
    again(&mut out, 1);
    assert!((out[0] - 4_000. / 32_768.).abs() < 1e-6, "{out:?}");
}

fn long(bytes: Vec<u8>, ext: &str) -> Result<Sound, ClipError> {
    let sound = Sound::open(bytes, Some(ext), 0, &AtomicBool::new(false))?;
    assert!(matches!(sound, Sound::Long(_)));
    Ok(sound)
}

/// `frames` mono frames of the callback `f`, waiting for the decoder where
/// it is behind: `at` tells how far it came.
fn listen(f: &mut Fill, head: &Playhead, frames: usize) -> Vec<f32> {
    let mut heard = Vec::new();
    for _ in 0..20_000 {
        let before = head.position();
        let mut out = vec![0.; 1];
        f(&mut out, 1);
        if out[0] != 0. || head.position() > before {
            heard.extend(out);
        } else {
            std::thread::park_timeout(Duration::from_millis(1));
        }
        if heard.len() == frames || !head.is_playing() {
            break;
        }
    }
    heard
}

/// A long clip sounds as the same clip decoded beforehand, from its start
/// and from a place it jumps to.
#[test]
fn a_long_clip_plays_what_the_whole_one_does() {
    let samples: Vec<i16> = (0..48_000).map(|i| (i % 30_000) as i16 + 1).collect();
    let bytes = wav(48_000, 1, &samples);
    let sound = long(bytes.clone(), "wav").unwrap();
    assert_eq!(sound.duration(), Duration::from_secs(1));
    let head = Arc::new(sound.playhead());
    head.play();
    let mut f = sound.fill(Arc::clone(&head));
    let want = |from: usize| -> Vec<f32> {
        let some = samples.iter().skip(from).take(50);
        some.map(|s| f32::from(*s) / 32_768.).collect()
    };
    assert_eq!(listen(&mut f, &head, 50), want(0));
    for (to, frame) in [(0.75, 36_000), (0.25, 12_000)] {
        head.seek_to(to);
        assert!((head.fraction() - to).abs() < f32::EPSILON, "shown at once");
        assert_eq!(listen(&mut f, &head, 50), want(frame));
    }
    // The output closed and opened again goes on from there.
    drop(f);
    let mut again = sound.fill(Arc::clone(&head));
    let next = listen(&mut again, &head, 1);
    assert!((next[0] - f32::from(samples[12_049]) / 32_768.).abs() < 1e-3);
}

/// A long voice message: its length comes from its packets, and it plays to
/// its end, pauses there, and starts over.
#[test]
fn a_long_voice_message_ends_and_starts_over() {
    let bytes = ogg_opus(1, 48_000).unwrap();
    let whole = decode_clip_(bytes.clone(), Some("ogg")).unwrap();
    let sound = long(bytes, "ogg").unwrap();
    assert_eq!(sound.duration(), whole.duration());
    let head = Arc::new(sound.playhead());
    head.play();
    head.seek_to(0.9);
    let mut f = sound.fill(Arc::clone(&head));
    let mut out = vec![0.; 480];
    for _ in 0..2_000 {
        f(&mut out, 1);
        if !head.is_playing() {
            break;
        }
        std::thread::park_timeout(Duration::from_millis(1));
    }
    assert!(!head.is_playing());
    assert_eq!(head.position(), whole.duration());
    head.play();
    assert_eq!(head.position(), Duration::ZERO);
    assert_eq!(listen(&mut f, &head, 20).len(), 20);
    assert!(head.is_playing() && head.position() < Duration::from_millis(10));
}

/// Edge case: jumps faster than the decoder makes them end at the last one,
/// also while paused.
#[test]
fn many_jumps_in_a_long_clip_end_at_the_last() {
    let samples: Vec<i16> = (0..30_000).map(|i| i as i16 + 1).collect();
    let sound = long(wav(48_000, 1, &samples), "wav").unwrap();
    let head = Arc::new(sound.playhead());
    let mut f = sound.fill(Arc::clone(&head));
    for i in 0..200_u16 {
        head.seek_to(f32::from(i) / 200.);
        f(&mut [0.; 8], 1);
    }
    head.seek_to(0.5);
    head.play();
    let got = listen(&mut f, &head, 10);
    let want: Vec<f32> = (15_001..15_011_i16)
        .map(|s| f32::from(s) / 32_768.)
        .collect();
    assert_eq!(got, want);
}

/// Edge case: a file cut short plays up to the cut, and one that is no
/// sound file does not open.
#[test]
fn a_cut_or_broken_long_file_does_not_hang() {
    let samples = vec![8_192; 4_800];
    let mut bytes = wav(48_000, 1, &samples);
    bytes.truncate(bytes.len() / 2);
    let sound = long(bytes, "wav").unwrap();
    let head = Arc::new(sound.playhead());
    head.play();
    let mut f = sound.fill(Arc::clone(&head));
    let heard = listen(&mut f, &head, 10_000);
    assert!(
        !head.is_playing() && (2_300..2_420).contains(&heard.len()),
        "{}",
        heard.len()
    );
    let none = Sound::open(
        b"no sound".to_vec(),
        Some("mp3"),
        0,
        &AtomicBool::new(false),
    );
    assert_eq!(none.unwrap_err(), ClipError::Unsupported);
}

fn open(bytes: Vec<u8>, ext: &str, most: usize) -> Result<Sound, ClipError> {
    Sound::open(bytes, Some(ext), most, &AtomicBool::new(false))
}

/// Edge case: a header that names a rate no sound has. The clip does not
/// open, decoded beforehand or not; the rate says how much memory playing it,
/// or playing it faster, takes.
#[test]
fn a_clip_with_an_absurd_shape_does_not_open() {
    let mut fast = wav(48_000, 1, &[8_192; 4_800]);
    fast[24..28].copy_from_slice(&u32::MAX.to_le_bytes());
    let wide = wav(48_000, 9, &[8_192; 4_800]);
    for most in [0, MAX_CLIP_SAMPLES] {
        for bytes in [&fast, &wide] {
            let sound = open(bytes.clone(), "wav", most);
            assert_eq!(sound.unwrap_err(), ClipError::Unsupported);
        }
        assert!(open(wav(384_000, 8, &[8_192; 4_800]), "wav", most).is_ok());
    }
}
