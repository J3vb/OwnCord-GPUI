//! Property tests for the sanitiser and the AST invariants (section 12:
//! 256 cases per PR; `PROPTEST_CASES=10000` nightly).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: helpers outside #[test] fns in an integration test; clippy.toml allows these in tests"
)]

use owncord_text::{
    Block, BlockKind, ELLIPSIS, PlainTextLimits, RichText, RichTextParts, Run, RunKind, Style,
    TextRange, is_bidi_control, is_zero_width, sanitize_plain,
};
use proptest::prelude::*;
use std::sync::Arc;
use unicode_normalization::char::is_combining_mark;

/// Text that leans on the characters the sanitiser cares about.
fn hostile_text() -> impl Strategy<Value = String> {
    let interesting = prop_oneof![
        any::<char>(),
        Just('\u{202E}'),
        Just('\u{2066}'),
        Just('\u{200B}'),
        Just('\u{200D}'),
        Just('\u{FEFF}'),
        Just('\u{0301}'),
        Just('\u{0336}'),
        Just('\n'),
        Just('\r'),
        Just('\t'),
        Just('\u{0}'),
        Just('\u{9b}'),
        Just('\u{2028}'),
        Just('a'),
        Just('日'),
    ];
    prop::collection::vec(interesting, 0..200).prop_map(|v| v.into_iter().collect())
}

fn limits() -> impl Strategy<Value = PlainTextLimits> {
    (1_usize..80, any::<bool>(), 0_usize..5).prop_map(|(max_chars, single_line, run)| {
        PlainTextLimits {
            max_chars,
            single_line,
            max_combining_run: run,
        }
    })
}

proptest! {
    #[test]
    fn output_obeys_every_rule(input in hostile_text(), limits in limits()) {
        let out = sanitize_plain(&input, limits);
        prop_assert!(out.chars().count() <= limits.max_chars);
        let mut zw = 0;
        let mut marks = 0;
        for c in out.chars() {
            prop_assert!(!is_bidi_control(c), "bidi control {c:?}");
            prop_assert!(c == '\n' || !c.is_control(), "control {c:?}");
            prop_assert!(c != '\r' && c != '\t');
            if limits.single_line {
                let line_break = matches!(c, '\n' | '\u{2028}' | '\u{2029}');
                prop_assert!(!line_break, "line break in single-line output");
            }
            if is_zero_width(c) { zw += 1; marks = 0; }
            else if is_combining_mark(c) { marks += 1; zw = 0; }
            else { zw = 0; marks = 0; }
            prop_assert!(zw <= 1, "zero-width run");
            prop_assert!(marks <= limits.max_combining_run, "combining run");
        }
    }

    #[test]
    fn sanitising_is_idempotent(input in hostile_text(), limits in limits()) {
        let once = sanitize_plain(&input, limits).into_owned();
        let twice = sanitize_plain(&once, limits);
        prop_assert_eq!(&once, twice.as_ref());
    }

    #[test]
    fn printable_ascii_within_the_cap_is_untouched(input in "[ -~]{0,60}") {
        let out = sanitize_plain(&input, PlainTextLimits::NAME);
        prop_assert_eq!(out.as_ref(), input.as_str());
    }

    #[test]
    fn a_cut_ends_in_an_ellipsis(input in "[a-z]{10,100}", max in 1_usize..10) {
        let limits = PlainTextLimits { max_chars: max, single_line: true, max_combining_run: 2 };
        let out = sanitize_plain(&input, limits);
        prop_assert_eq!(out.chars().count(), max);
        prop_assert_eq!(out.chars().last(), Some(ELLIPSIS));
    }

    #[test]
    fn plain_rich_text_covers_its_input(input in any::<String>()) {
        let r = RichText::plain(&input);
        prop_assert_eq!(r.text(), input.as_str());
        prop_assert_eq!(r.runs().len(), 1);
        prop_assert_eq!(r.run_text(&r.runs()[0]), input.as_str());
        // Rebuilding from its own parts passes the checked constructor.
        let rebuilt = RichText::new(r.to_parts());
        prop_assert_eq!(rebuilt.as_ref(), Ok(&r));
    }

    #[test]
    fn checked_constructor_accepts_exactly_valid_splits(
        input in "[a-zé日]{0,40}",
        cuts in prop::collection::vec(0_usize..200, 0..8),
    ) {
        // Split the text at arbitrary byte positions; valid only when every
        // cut is on a char boundary.
        let mut points: Vec<usize> = cuts.iter().map(|c| c % (input.len() + 1)).collect();
        points.push(0);
        points.push(input.len());
        points.sort_unstable();
        points.dedup();
        let runs: Vec<Run> = points
            .windows(2)
            .map(|w| Run {
                range: TextRange { start: w[0] as u32, end: w[1] as u32 },
                style: Style::NONE,
                kind: RunKind::Text,
                link: None,
                spoiler: None,
            })
            .collect();
        let blocks = vec![Block {
            kind: BlockKind::Paragraph,
            quote: 0,
            first_run: 0,
            end_run: runs.len() as u32,
        }];
        let valid = points.iter().all(|&p| input.is_char_boundary(p));
        let built = RichText::new(RichTextParts {
            text: Arc::from(input.as_str()),
            runs,
            blocks,
            ..RichTextParts::default()
        });
        prop_assert_eq!(built.is_ok(), valid);
        if let Ok(r) = built {
            let joined: String = r.runs().iter().map(|run| r.run_text(run)).collect();
            prop_assert_eq!(joined, input);
        }
    }
}
