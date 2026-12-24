//! The parts of a file that people read: every line of Markdown, elsewhere
//! the comments and the `reason = "..."` strings.

use std::sync::LazyLock;

use regex::Regex;

use super::pattern;

/// What a file is, as far as comments go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Markdown,
    Rust,
    /// Comments start with `#`.
    Hash,
}

impl Kind {
    pub fn of(rel: &str) -> Option<Self> {
        match rel.rsplit_once('.')?.1 {
            "md" => Some(Self::Markdown),
            "rs" => Some(Self::Rust),
            "toml" | "yml" | "sh" | "py" | "ps1" => Some(Self::Hash),
            _ => None,
        }
    }
}

pub struct File {
    pub rel: String,
    pub kind: Kind,
    pub text: String,
}

/// A line people read, with its number in the file.
pub type Line<'a> = (usize, &'a str);

/// Comments, and what could look like one from the inside: strings and
/// characters. The first that begins at a place wins.
static RUST: LazyLock<Regex> = LazyLock::new(|| {
    let raw = ["", "#", "##"].map(|h| format!(r#"r{h}"(?s:.*?)"{h}"#));
    let others = [
        r"//[^\n]*",
        r"/\*(?s:.*?)\*/",
        r#"(?:\breason = )?"(?:[^"\\]|\\(?s:.))*""#,
        r"'(?:[^'\\]|\\[^\n]{1,10}?)'",
    ];
    pattern(&[raw.join("|"), others.join("|")].join("|"))
});

/// A `#` with a space behind it: not a colour, not a shell variable.
static HASH: LazyLock<Regex> =
    LazyLock::new(|| pattern(r#"(?:^|\s)#+(?:\s.*)?$|\breason = "[^"]*""#));

/// Rust code without its comments, and without its strings unless `strings`.
pub fn code(text: &str, strings: bool) -> String {
    let kept = |found: &regex::Captures<'_>| match &found[0] {
        part if part.starts_with("//") || part.starts_with("/*") || !strings => " ".to_owned(),
        part => part.to_owned(),
    };
    RUST.replace_all(text, kept).into_owned()
}

impl File {
    pub fn lines(&self) -> Vec<Line<'_>> {
        let all = self.text.lines().enumerate().map(|(i, line)| (i + 1, line));
        match self.kind {
            Kind::Markdown => all.collect(),
            Kind::Hash => all
                .filter_map(|(number, line)| Some((number, HASH.find(line)?.as_str())))
                .collect(),
            Kind::Rust => self.rust_comments(),
        }
    }

    fn rust_comments(&self) -> Vec<Line<'_>> {
        let (mut number, mut seen, mut out) = (1, 0, Vec::new());
        for found in RUST.find_iter(&self.text) {
            let part = found.as_str();
            if !["//", "/*", "reason"].iter().any(|s| part.starts_with(s)) {
                continue;
            }
            let before = &self.text[seen..found.start()];
            number += before.bytes().filter(|b| *b == b'\n').count();
            seen = found.start();
            out.extend(part.lines().enumerate().map(|(i, line)| (number + i, line)));
        }
        out
    }

    /// Lines of Markdown outside ``` blocks.
    pub fn prose(&self) -> impl Iterator<Item = Line<'_>> {
        let mut fenced = false;
        self.lines().into_iter().filter(move |(_, line)| {
            let fence = line.trim_start().starts_with("```");
            fenced ^= fence;
            !fenced && !fence
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(rel: &str, text: &str) -> Vec<(usize, String)> {
        let file = File {
            rel: rel.to_owned(),
            kind: Kind::of(rel).unwrap(),
            text: text.to_owned(),
        };
        let lines = file.lines().into_iter();
        lines.map(|(n, line)| (n, line.to_owned())).collect()
    }

    // Edge case: `//` in a string is no comment, and a quote in a comment or a
    // character does not open a string.
    #[test]
    fn only_comments_and_reasons_of_rust_are_read() {
        let text = r##"//! It's one
let a = "https://x \" // no"; // two
let b = ['"', '\'', '\u{1f600}']; /* three
four */ fn f<'a>(x: &'a str) {} // five
let c = r#"" // no"#;
#[expect(dead_code, reason = "six")]
"##;
        let want = [
            (1, "//! It's one"),
            (2, "// two"),
            (3, "/* three"),
            (4, "four */"),
            (4, "// five"),
            (6, "reason = \"six\""),
        ];
        let want: Vec<_> = want.iter().map(|(n, l)| (*n, (*l).to_owned())).collect();
        assert_eq!(read("a.rs", text), want);
    }

    #[test]
    fn a_colour_and_a_shell_variable_are_no_comments() {
        let text = "a = \"#123\" # one\nb { color: #8881; } ${#list}\n";
        assert_eq!(read("a.toml", text), [(1, " # one".to_owned())]);
    }
}
