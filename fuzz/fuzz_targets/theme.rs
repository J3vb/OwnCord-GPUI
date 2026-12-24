//! A theme file somebody shared: what is read from it can be written and
//! gives the same colours again.
#![no_main]

use libfuzzer_sys::fuzz_target;
use owncord_client::themes::{ThemeStore, to_css};

fuzz_target!(|data: &[u8]| {
    let Ok(css) = std::str::from_utf8(data) else {
        return;
    };
    let themes = ThemeStore::default();
    if themes.import("theme.css", css, "dark", "Theme").is_err() {
        return;
    }
    let read = |i: usize| themes.list().get(i).map(|t| t.colors.clone());
    let Some(colors) = read(0) else {
        return;
    };
    let pairs = colors.iter().map(|(k, v)| (k.as_str(), v.as_str()));
    let again = to_css("Theme", pairs);
    assert!(themes.import("again.css", &again, "dark", "Theme").is_ok());
    assert_eq!(read(1).as_ref(), Some(&colors));
});
