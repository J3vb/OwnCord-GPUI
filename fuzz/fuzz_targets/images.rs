//! Picture bytes from a server or another site, and from the clipboard.
#![no_main]

use libfuzzer_sys::fuzz_target;
use owncord_client::images::{Fit, animate, bmp_to_png, decode};

const FIT: Fit = Fit {
    width: 256,
    height: 256,
};

fuzz_target!(
    init: {
        // The decoder turns a panic in a codec into an error; the fuzzer's
        // own hook would abort before it could.
        let _ = std::panic::take_hook();
    },
    |data: &[u8]| {
        let _ = decode(data, Some(FIT));
        let mut frames = 0;
        let _ = animate(data, FIT, |_, _| {
            frames += 1;
            frames < 20
        });
        let _ = bmp_to_png(data);
    }
);
