//! What a file may state about itself: how long a clip is (D-156).

use std::sync::atomic::AtomicBool;
use std::time::Duration;

use owncord_client::clips::{ClipError, MAX_CLIP_SAMPLES, Sound};

fn open(bytes: Vec<u8>, ext: &str, most: usize) -> Result<Sound, ClipError> {
    Sound::open(bytes, Some(ext), most, &AtomicBool::new(false))
}

/// An EBML element of a WebM.
fn element(id: &[u8], data: &[u8]) -> Vec<u8> {
    let size = (data.len() as u64 | 1 << 56).to_be_bytes();
    [id, &size, data].concat()
}

/// A WebM with one packet of 16-bit sound at `rate`, which says it lasts
/// `ticks` seconds.
fn webm(rate: f64, ticks: u64) -> Vec<u8> {
    let track = [
        element(&[0xD7], &[1]),       // number
        element(&[0x73, 0xC5], &[1]), // UID
        element(&[0x83], &[2]),       // audio
        element(&[0x86], b"A_PCM/INT/LIT"),
        element(
            &[0xE1],
            &[
                element(&[0xB5], &rate.to_be_bytes()),
                element(&[0x9F], &[1]),        // channels
                element(&[0x62, 0x64], &[16]), // bits
            ]
            .concat(),
        ),
    ]
    .concat();
    let block = [&[0x81, 0, 0, 0][..], &[0, 32].repeat(8)].concat();
    let group = [
        element(&[0xA1], &block),
        element(&[0x9B], &ticks.to_be_bytes()),
    ]
    .concat();
    let cluster = [element(&[0xE7], &[0]), element(&[0xA0], &group)].concat();
    let info = [
        element(&[0x2A, 0xD7, 0xB1], &1_000_000_000_u32.to_be_bytes()),
        element(&[0x4D, 0x80], b"test"), // muxing app
        element(&[0x57, 0x41], b"test"), // writing app
    ]
    .concat();
    let segment = [
        element(&[0x15, 0x49, 0xA9, 0x66], &info),
        element(&[0x16, 0x54, 0xAE, 0x6B], &element(&[0xAE], &track)),
        element(&[0x1F, 0x43, 0xB6, 0x75], &cluster),
    ]
    .concat();
    [
        element(&[0x1A, 0x45, 0xDF, 0xA3], &element(&[0x42, 0x82], b"webm")),
        element(&[0x18, 0x53, 0x80, 0x67], &segment),
    ]
    .concat()
}

/// Edge case: the packets of a file say how long it is, whatever they hold.
#[test]
fn a_clip_that_says_it_lasts_for_years_does_not_open() {
    for most in [0, MAX_CLIP_SAMPLES] {
        let day = open(webm(1., 86_400), "webm", most).unwrap();
        assert!(day.duration() <= Duration::from_secs(86_400));
        for ticks in [u64::MAX, 100_000_000] {
            let sound = open(webm(1., ticks), "webm", most);
            assert_eq!(
                sound.map(|s| s.duration()).unwrap_err(),
                ClipError::Unsupported
            );
        }
    }
}
