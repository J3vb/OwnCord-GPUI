//! A link the system hands to the app.
#![no_main]

use libfuzzer_sys::fuzz_target;
use owncord_text::deep_link::{notice_token, parse};

fuzz_target!(|data: &[u8]| {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    let _ = notice_token(text);
    if let Ok(link) = parse(text) {
        assert_eq!(parse(&link.format()), Ok(link));
    }
});
