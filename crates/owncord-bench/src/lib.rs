//! `owncord-bench` (dev).
//!
//! Owns: Fixtures and benchmarks: 10k-message channels, images, video.
//!
//! Never: Never a normal dependency of a production crate (dev-dependencies
//! only).
//!
//! Layer rules: `docs/architecture/02-crates.md` section 2.3 and 2.4.
//!
//! [`message_text`] is the seeded message mix of the B5 scroll measurement:
//! mostly short lines, with wrapping paragraphs, mentions, code blocks,
//! quotes, lists, links, spoilers and headings in fixed shares, so every
//! run scrolls the same content.

mod process;

pub use process::{main_thread_ticks, own_memory_mb};

/// The share of each kind of message, in percent; they add up to 100.
const MIX: [(Kind, u64); 10] = [
    (Kind::Short, 42),
    (Kind::Medium, 18),
    (Kind::Long, 10),
    (Kind::Mention, 8),
    (Kind::Code, 5),
    (Kind::Quote, 5),
    (Kind::List, 4),
    (Kind::Link, 4),
    (Kind::Spoiler, 2),
    (Kind::Heading, 2),
];

#[derive(Debug, Clone, Copy)]
enum Kind {
    Short,
    Medium,
    Long,
    Mention,
    Code,
    Quote,
    List,
    Link,
    Spoiler,
    Heading,
}

const WORDS: [&str; 32] = [
    "game", "night", "later", "bring", "the", "playlist", "photo", "hike", "lounge", "server",
    "update", "patch", "build", "works", "again", "after", "restart", "voice", "channel", "quiet",
    "today", "tomorrow", "maybe", "sure", "thanks", "nice", "weekend", "plans", "ready", "five",
    "minutes", "coffee",
];

/// A small, fast generator (xorshift64*); deterministic per seed.
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        // Mix the seed so neighbouring seeds start far apart; never zero.
        Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    /// A value in `0..n` (`n` > 0).
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }

    fn word(&mut self) -> &'static str {
        let i = usize::try_from(self.below(WORDS.len() as u64)).unwrap_or(0);
        WORDS.get(i).copied().unwrap_or("word")
    }

    fn words(&mut self, n: u64) -> String {
        let mut s = String::new();
        for i in 0..n {
            if i > 0 {
                s.push(' ');
            }
            s.push_str(self.word());
        }
        s
    }
}

fn kind(roll: u64) -> Kind {
    let mut at = 0;
    for (k, share) in MIX {
        at += share;
        if roll < at {
            return k;
        }
    }
    Kind::Short
}

/// The markup of message `i` of the B5 channel. `users` is how many members
/// mentions pick from (ids `1..=users`).
pub fn message_text(i: u64, users: u64) -> String {
    let mut r = Rng::new(i);
    let user = 1 + r.below(users);
    match kind(r.below(100)) {
        Kind::Short => {
            let n = 2 + r.below(8);
            r.words(n)
        }
        Kind::Medium => {
            let (a, b) = (6 + r.below(10), 6 + r.below(10));
            format!("{}. {}?", r.words(a), r.words(b))
        }
        Kind::Long => {
            let n = 60 + r.below(80);
            r.words(n)
        }
        Kind::Mention => {
            let n = 3 + r.below(8);
            match r.below(3) {
                0 => format!("<@{user}> {}", r.words(n)),
                1 => format!("{} <@&{}> **{}**", r.words(n), 1 + r.below(3), r.word()),
                _ => format!("@everyone {} <t:{}:R>", r.words(n), 1_700_000_000 + i),
            }
        }
        Kind::Code => {
            let lines = 3 + r.below(6);
            let body: Vec<String> = (0..lines)
                .map(|l| format!("let {} = {}({l});", r.word(), r.word()))
                .collect();
            format!("look:\n```rust\n{}\n```", body.join("\n"))
        }
        Kind::Quote => {
            let (a, b) = (8 + r.below(12), 3 + r.below(6));
            format!("> {}\n{}", r.words(a), r.words(b))
        }
        Kind::List => {
            let items = 2 + r.below(4);
            let lines: Vec<String> = (0..items)
                .map(|_| {
                    let n = 2 + r.below(5);
                    format!("- {}", r.words(n))
                })
                .collect();
            lines.join("\n")
        }
        Kind::Link => {
            let n = 3 + r.below(6);
            format!(
                "{} https://example.com/{}/{} and [the notes](https://docs.example.org/{})",
                r.words(n),
                r.word(),
                i,
                r.word()
            )
        }
        Kind::Spoiler => {
            let (a, b) = (2 + r.below(4), 3 + r.below(6));
            format!("{} ||{}|| `{}`", r.words(a), r.words(b), r.word())
        }
        Kind::Heading => {
            let (a, b) = (2 + r.below(3), 8 + r.below(10));
            format!("## {}\n{}", r.words(a), r.words(b))
        }
    }
}

/// Messages `0..count` of the B5 channel, oldest first.
pub fn channel_texts(count: u64, users: u64) -> Vec<String> {
    (0..count).map(|i| message_text(i, users)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mix_adds_up_and_runs_are_repeatable() {
        assert_eq!(MIX.iter().map(|(_, s)| s).sum::<u64>(), 100);
        assert_eq!(channel_texts(50, 5), channel_texts(50, 5));
        let texts = channel_texts(10_000, 5);
        assert!(texts.iter().any(|t| t.contains("```")));
        assert!(texts.iter().any(|t| t.contains("||")));
        assert!(texts.iter().any(|t| t.starts_with("> ")));
        assert!(texts.iter().all(|t| !t.is_empty()));
    }
}
