//! The preview of a page on another site: Open Graph tags or oEmbed.
#![no_main]

use libfuzzer_sys::fuzz_target;
use owncord_transport::fuzz_page;

fuzz_target!(|data: &[u8]| {
    fuzz_page("text/html", data);
    fuzz_page("application/json", data);
});
