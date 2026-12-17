//! Message markup: any text parses, server-sized text without falling back, the result passes the checked
//! constructor, parsing is deterministic, and every link the parser keeps
//! passes the link policy.
#![no_main]

use libfuzzer_sys::fuzz_target;
use owncord_text::link::check_link;
use owncord_text::{RichText, parse, try_parse};

fuzz_target!(|text: &str| {
    let rich = parse(text);
    assert_eq!(RichText::new(rich.to_parts()).as_ref(), Ok(&rich));
    assert_eq!(parse(text), rich);
    // A message a server stores (4,000 characters) never falls back to plain.
    if text.chars().count() <= 4_000 {
        assert!(try_parse(text).is_some());
    }
    for link in rich.links() {
        assert!(check_link(&link.target, link.form, |_| false).is_some());
    }
});
