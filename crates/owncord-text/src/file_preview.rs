//! Which attached text files show their start in the chat, and the text they
//! show.
//!
//! Ported from J3vb/OwnCord `Client/src/features/messaging/textPreview.ts`.

use std::sync::Arc;

use crate::highlight::{Language, Token, highlight};
use crate::sanitize::push_message_text;

/// The bytes asked of a file, and the most that is ever read.
pub const MAX_BYTES: usize = 64 * 1024;
/// The most lines an expanded preview holds.
pub const MAX_LINES: usize = 2000;
/// The lines shown until it is expanded.
pub const COLLAPSED_LINES: usize = 6;
/// The most characters of one line that show: every frame lays all of them out.
const MAX_LINE_CHARS: usize = 2000;
/// The most bytes a preview holds, as tabs grow into spaces.
const MAX_SHOWN: usize = 2 * MAX_BYTES;

const TAB: usize = 8;

/// What a file that previews holds, told by its name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileType {
    /// The name of the format.
    pub name: &'static str,
    /// The language to colour it as; `None` leaves it plain.
    pub language: Option<Language>,
}

/// The type of the file `filename`, or `None` for one that does not preview.
/// HTML, SVG and XML are left out on purpose.
#[must_use]
pub fn file_type(filename: &str) -> Option<FileType> {
    let (_, ext) = filename.rsplit_once('.')?;
    let (name, tag) = match ext.to_ascii_lowercase().as_str() {
        "txt" | "text" => ("Text", ""),
        "log" => ("Log", ""),
        "md" | "markdown" => ("Markdown", ""),
        "csv" => ("CSV", ""),
        "tsv" => ("TSV", ""),
        "ini" => ("INI", ""),
        "toml" => ("TOML", ""),
        "cfg" | "conf" => ("Config", ""),
        "rb" => ("Ruby", ""),
        "php" => ("PHP", ""),
        "lua" => ("Lua", ""),
        "kt" => ("Kotlin", ""),
        "swift" => ("Swift", ""),
        "py" => ("Python", "python"),
        "js" | "mjs" | "cjs" | "jsx" => ("JavaScript", "javascript"),
        "ts" | "tsx" => ("TypeScript", "typescript"),
        "json" | "jsonc" => ("JSON", "json"),
        "sql" => ("SQL", "sql"),
        "go" => ("Go", "go"),
        "rs" => ("Rust", "rust"),
        "c" | "h" => ("C", "c"),
        "cpp" | "cc" | "cxx" | "hpp" => ("C++", "cpp"),
        "cs" => ("C#", "csharp"),
        "java" => ("Java", "java"),
        "sh" | "bash" | "zsh" => ("Shell", "bash"),
        "yml" | "yaml" => ("YAML", "yaml"),
        "diff" | "patch" => ("Diff", "diff"),
        "css" => ("CSS", "css"),
        "scss" => ("SCSS", "css"),
        _ => return None,
    };
    Some(FileType {
        name,
        language: Language::of_tag(tag),
    })
}

/// Text with its coloured pieces.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Colored {
    /// The text, without a newline at its end.
    pub text: Arc<str>,
    /// The pieces to colour, as ranges of `text`.
    pub tokens: Vec<Token>,
}

/// The start of a text file as a preview shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Preview {
    /// The lines shown until it is expanded.
    pub head: Colored,
    /// Every line it holds.
    pub full: Colored,
    /// The lines `full` holds.
    pub lines: usize,
    /// The file has more than `full`.
    pub truncated: bool,
    /// It was cut at [`MAX_LINES`] rather than at [`MAX_BYTES`].
    pub line_capped: bool,
}

/// The preview of a file of `size` bytes that starts with `data`, or `None`
/// for one that is not text. Direction controls and other control characters
/// are dropped and tabs become spaces.
#[must_use]
pub fn preview_text(data: &[u8], size: u64, language: Option<Language>) -> Option<Preview> {
    let data = data.get(..MAX_BYTES).unwrap_or(data);
    if data.contains(&0) {
        return None;
    }
    let decoded = String::from_utf8_lossy(data);
    let mut text = decoded.strip_prefix('\u{FEFF}').unwrap_or(&decoded);
    // A character cut in two at the limit reads as a replacement character.
    if data.len() >= MAX_BYTES {
        text = text.strip_suffix('\u{FFFD}').unwrap_or(text);
    }
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let body = text.strip_suffix('\n').unwrap_or(&text);
    let mut full = String::with_capacity(body.len());
    let mut head_end = None;
    let mut lines = 0usize;
    let mut filled = false;
    let mut rest = (!text.is_empty()).then(|| body.split('\n'));
    for line in rest.iter_mut().flatten().take(MAX_LINES) {
        if full.len() >= MAX_SHOWN {
            filled = true;
            break;
        }
        if lines == COLLAPSED_LINES {
            head_end = Some(full.len());
        }
        if lines > 0 {
            full.push('\n');
        }
        push_line(&mut full, line);
        lines = lines.saturating_add(1);
    }
    let line_capped = !filled && rest.and_then(|mut r| r.next()).is_some();
    let read = u64::try_from(data.len()).unwrap_or(u64::MAX);
    let head = full.get(..head_end.unwrap_or(full.len())).unwrap_or(&full);
    Some(Preview {
        head: colored(head, language),
        full: colored(&full, language),
        lines,
        truncated: filled || line_capped || size > read,
        line_capped,
    })
}

fn push_line(out: &mut String, line: &str) {
    let from = out.len();
    let mut marks = 0;
    let mut column = 0usize;
    for (i, part) in line.split('\t').enumerate() {
        if column > MAX_LINE_CHARS {
            break;
        }
        if i > 0 {
            let spaces = TAB.saturating_sub(column.checked_rem(TAB).unwrap_or(0));
            out.extend(std::iter::repeat_n(' ', spaces));
            column = column.saturating_add(spaces);
        }
        let start = out.len();
        for piece in part.split(char::is_control) {
            push_message_text(out, piece, &mut marks);
        }
        let added = out.get(start..).unwrap_or_default().chars().count();
        column = column.saturating_add(added);
    }
    let shown = out.get(from..).unwrap_or_default();
    if let Some((cut, _)) = shown.char_indices().nth(MAX_LINE_CHARS) {
        out.truncate(from.saturating_add(cut));
        out.push('…');
    }
}

fn colored(text: &str, language: Option<Language>) -> Colored {
    let out = highlight(text, language);
    Colored {
        text: out.text.into(),
        tokens: out.tokens,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text_of(data: &[u8]) -> Preview {
        preview_text(data, data.len() as u64, None).unwrap()
    }

    #[test]
    fn the_name_says_what_previews() {
        for (name, shown) in [
            ("a.TXT", "Text"),
            (".env.cfg", "Config"),
            ("x.scss", "SCSS"),
        ] {
            assert_eq!(file_type(name).map(|t| t.name), Some(shown), "{name}");
        }
        assert_eq!(
            file_type("main.rs").and_then(|t| t.language),
            Some(Language::Rust)
        );
        assert_eq!(file_type("notes.md").and_then(|t| t.language), None);
        for name in ["page.html", "i.svg", "a.xml", "Makefile", "a.exe"] {
            assert_eq!(file_type(name), None, "{name}");
        }
    }

    #[test]
    fn lines_are_counted_without_the_last_newline() {
        for (data, lines) in [("", 0), ("\n", 1), ("a", 1), ("a\n", 1), ("a\r\n\r\n", 2)] {
            assert_eq!(text_of(data.as_bytes()).lines, lines, "{data:?}");
        }
        let p = text_of(b"\xEF\xBB\xBF1\r2\n3\n4\n5\n6\n7\n8\n");
        assert_eq!(&*p.head.text, "1\n2\n3\n4\n5\n6");
        assert_eq!(&*p.full.text, "1\n2\n3\n4\n5\n6\n7\n8");
        assert!(!p.truncated && !p.line_capped);
    }

    #[test]
    fn a_long_file_is_cut_at_the_line_and_byte_limits() {
        let p = text_of("x\n".repeat(MAX_LINES).as_bytes());
        assert!(!p.line_capped && p.lines == MAX_LINES);
        let p = text_of("x\n".repeat(MAX_LINES + 1).as_bytes());
        assert!(p.line_capped && p.truncated && p.lines == MAX_LINES);

        let mut data = format!("{}\n", "a".repeat(999)).repeat(66).into_bytes();
        data.truncate(MAX_BYTES - 1);
        data.extend_from_slice("é tail".as_bytes());
        let p = preview_text(&data, data.len() as u64, None).unwrap();
        assert_eq!(p.full.text.len(), MAX_BYTES - 1, "no half character");
        assert!(p.truncated && !p.line_capped);
    }

    #[test]
    fn a_file_with_a_nul_byte_is_not_text() {
        assert_eq!(preview_text(b"MZ\0\x01", 4, None), None);
    }

    #[test]
    fn controls_are_dropped_and_tabs_line_up() {
        let p = text_of("a\tb\n\u{202E}c\u{1b}[31md\u{7}\n12345678\te".as_bytes());
        assert_eq!(&*p.full.text, "a       b\nc[31md\n12345678        e");
    }

    #[test]
    fn a_long_line_is_cut() {
        let p = text_of(format!("{}\nend", "é".repeat(MAX_LINE_CHARS + 1)).as_bytes());
        let first = format!("{}…", "é".repeat(MAX_LINE_CHARS));
        assert_eq!(*p.full.text, format!("{first}\nend"));
    }

    #[test]
    fn tabs_do_not_grow_a_file_without_end() {
        let data = format!("{}\n", "\t".repeat(200)).repeat(MAX_LINES);
        let p = preview_text(&data.as_bytes()[..MAX_BYTES], MAX_BYTES as u64, None).unwrap();
        assert!(p.full.text.len() <= MAX_SHOWN + 8 * MAX_LINE_CHARS);
        assert!(p.truncated && !p.line_capped);
    }

    #[test]
    fn code_is_coloured_in_both_parts() {
        let p = preview_text(b"fn a() {}\n", 10, Some(Language::Rust)).unwrap();
        assert_eq!(p.head, p.full);
        assert!(!p.full.tokens.is_empty());
    }
}
