//! Words in comments that only somebody who was there can follow: numbers of
//! a work plan, names of a lane, private places.

use std::sync::LazyLock;

use regex::Regex;

use super::{Problem, pattern};

/// What to look for, and what it is.
const WORDS: &[(&str, &str)] = &[
    (r"\bWP[ -]?\d", "a work package"),
    (
        r"(?:^|[\s(,;:])#[1-9]\d{2,4}\b",
        "a pull request, or another project's issue without its address",
    ),
    (r"\bCodex\b|\b[Rr]eview (?:round|finding)", "a review"),
    (r"/mnt/project|\bcmsg_|claude\.ai/", "a private place"),
    (r"\b(?:[Pp]hase|[Ww]eek) \d\b", "a step of the roadmap"),
    (
        r"\b[Ll]ane [A-Z]\b|\b(?:their|later) lanes\b",
        "a lane of the work",
    ),
];

static PATTERNS: LazyLock<Vec<(Regex, &str)>> = LazyLock::new(|| {
    let words = WORDS.iter();
    words.map(|(words, what)| (pattern(words), *what)).collect()
});

pub fn problems((number, line): (usize, &str)) -> Vec<Problem> {
    let found = PATTERNS.iter().filter_map(|(pattern, what)| {
        let words = pattern.find(line)?.as_str().trim();
        Some((
            number,
            format!("`{words}` names {what}; say what the code does and why"),
        ))
    });
    found.collect()
}
