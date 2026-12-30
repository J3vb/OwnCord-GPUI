//! Parity with the current client: every case in `highlight/expected.jsonl`
//! (written by `scripts/highlight-corpus.sh` from the client's source at the
//! pinned commit) must colour as the client colours it.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

use owncord_text::highlight::{Language, TokenStyle, highlight};
use serde_json::{Value, json};

fn class(style: TokenStyle) -> Value {
    match style {
        TokenStyle::Keyword => json!("keyword"),
        TokenStyle::String => json!("string"),
        TokenStyle::Comment => json!("comment"),
        TokenStyle::Number => json!("number"),
        TokenStyle::Inserted => json!("inserted"),
        TokenStyle::Deleted => json!("deleted"),
        TokenStyle::Ansi(_) => Value::Null,
    }
}

fn ansi(style: TokenStyle) -> Option<String> {
    let TokenStyle::Ansi(a) = style else {
        return None;
    };
    let mut names = Vec::new();
    for colour in [a.fg, a.bg] {
        if colour > 0 {
            names.push(format!("ansi-{colour}"));
        }
    }
    if a.bold {
        names.push("ansi-b".into());
    }
    if a.underline {
        names.push("ansi-u".into());
    }
    Some(names.join(" "))
}

/// The tokens as the client writes them, its plain runs included.
fn tokens(tag: &str, code: &str) -> Vec<Value> {
    let out = highlight(code, Language::of_tag(tag));
    let mut list = Vec::new();
    let mut at = 0;
    for t in &out.tokens {
        if t.range.start > at {
            list.push(json!([out.text[at..t.range.start], null]));
        }
        let text = &out.text[t.range.clone()];
        list.push(match ansi(t.style) {
            Some(names) => json!([text, null, names]),
            None => json!([text, class(t.style)]),
        });
        at = t.range.end;
    }
    if at < out.text.len() {
        list.push(json!([out.text[at..], null]));
    }
    list
}

#[test]
fn code_colours_as_in_the_current_client() {
    let path = std::env::var("OWNCORD_HIGHLIGHT_CORPUS").unwrap_or_else(|_| {
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/highlight/expected.jsonl"
        )
        .into()
    });
    let corpus = std::fs::read_to_string(path).unwrap();
    let mut wrong = Vec::new();
    for line in corpus.lines() {
        let (tag, code, expected): (String, String, Vec<Value>) =
            serde_json::from_str(line).unwrap();
        let got = tokens(&tag, &code);
        if got != expected {
            wrong.push(format!(
                "{tag} {code:?}\n  client: {expected:?}\n  here:   {got:?}"
            ));
        }
    }
    assert!(
        wrong.is_empty(),
        "{} differ:\n{}",
        wrong.len(),
        wrong
            .iter()
            .take(10)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
}
