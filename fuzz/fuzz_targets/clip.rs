//! A voice message or another sound file somebody sent.
#![no_main]

use std::sync::atomic::AtomicBool;

use libfuzzer_sys::fuzz_target;
use owncord_client::clips::decode_clip;

fuzz_target!(
    init: {
        // The decoder turns a panic in a codec into an error; the fuzzer's
        // own hook would abort before it could.
        let _ = std::panic::take_hook();
    },
    |data: &[u8]| {
        let _ = decode_clip(data.to_vec(), None, &AtomicBool::new(false));
    }
);
