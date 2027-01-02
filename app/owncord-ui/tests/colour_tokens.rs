//! Which colours the sources write words and signs in. The accent, green,
//! yellow and red of a theme fill things; what is read has tokens of its own
//! (`accent_text`, `text_positive`, `text_warning`, `text_danger`), which
//! are readable in every theme.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

use std::path::{Path, PathBuf};

/// Tokens that are not for words or signs.
const FILLS: [&str; 5] = ["accent", "green", "yellow", "red", "text_micro"];

/// Files that may use one all the same, and why.
const MAY: &[(&str, &str)] = &[
    // A star on the dark film over a picture, the same in every theme.
    ("gif_star.rs", "yellow"),
    ("gif_picker.rs", "yellow"),
    // The faint sign where a picture is still to come.
    ("sticker_picker.rs", "text_micro"),
    ("sticker.rs", "text_micro"),
    ("pictures.rs", "text_micro"),
    ("gif_thumb.rs", "text_micro"),
    // The sign before a channel's name in its header, as the current client
    // (`.ch-hash`).
    ("channel_heading.rs", "text_micro"),
    // "AFK", "Temp" and "2/5" on a voice channel, as there (`.ch-afk`).
    ("marks.rs", "text_micro"),
    // The language's name on a code block, as there (`.msg-codeblock-lang`).
    ("code_block.rs", "text_micro"),
    // The line numbers of a file's preview, as there
    // (`.msg-textpreview-gutter`).
    ("file_preview.rs", "text_micro"),
    // "Loading server data..." after a sign-in, as there
    // (`.connected-loader`).
    ("connected.rs", "text_micro"),
];

#[expect(
    clippy::disallowed_methods,
    reason = "D-442: reads the sources it checks"
)]
fn sources(dir: &Path, out: &mut Vec<(PathBuf, String)>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            if !path.ends_with("target") && !path.ends_with("tests") {
                sources(&path, out);
            }
        } else if path.extension().is_some_and(|e| e == "rs") {
            let text = std::fs::read_to_string(&path).unwrap();
            // One space for every break, so that a call can be read whole.
            let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
            out.push((path, text));
        }
    }
}

/// What stands between the bracket `text` starts after and its end.
fn argument(text: &str) -> &str {
    let mut open = 1_usize;
    let end = text.find(|c| {
        match c {
            '(' => open += 1,
            ')' => open -= 1,
            _ => {}
        }
        open == 0
    });
    &text[..end.unwrap_or(text.len())]
}

/// The fill colours named in `code`.
fn fills(code: &str) -> Vec<&'static str> {
    let named = |token: &str| {
        code.split('.').skip(1).any(|part| {
            let rest = part.trim_start().strip_prefix(token);
            rest.is_some_and(|r| !r.starts_with(|c: char| c.is_alphanumeric() || c == '_'))
        })
    };
    FILLS.into_iter().filter(|token| named(token)).collect()
}

#[test]
fn words_and_signs_are_not_written_in_a_colour_for_fills() {
    let app = concat!(env!("CARGO_MANIFEST_DIR"), "/..");
    let mut files = Vec::new();
    sources(Path::new(app), &mut files);
    assert!(files.len() > 100, "{} files", files.len());
    let mut wrong = Vec::new();
    for (path, text) in &files {
        let file = path.file_name().unwrap().to_str().unwrap();
        // The colour itself, and the one beside the icon or the text it is
        // for: `(IconName::Check, c.green)`.
        let calls = text.split(".text_color(").skip(1).map(argument);
        let pairs = ["(IconName::", "(Key::"].into_iter().flat_map(|start| {
            let after = text.split(start).skip(1).map(argument);
            after.filter_map(|inside| Some(inside.split_once(',')?.1))
        });
        for code in calls.chain(pairs) {
            for token in fills(code) {
                if !MAY.contains(&(file, token)) {
                    wrong.push(format!("{}: {token} in `{code}`", path.display()));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn a_fill_is_told_from_the_colour_for_words() {
    assert_eq!(
        fills("if on { c.accent } else { c.text_muted }"),
        ["accent"]
    );
    assert_eq!(fills("t.colors.green.opacity(0.5)"), ["green"]);
    assert!(fills("c.accent_text").is_empty() && fills("c.on_accent").is_empty());
    assert_eq!(argument("a(b), c) d"), "a(b), c");
}
