//! After J3vb/OwnCord (AGPL-3.0)
//! `Client/src-tauri/src/game_activity/libraries.rs`.
//!
//! VDF, the key and value text of Steam's files.

/// How many groups may lie inside each other in a file of Steam's, whose own
/// have four.
const MAX_DEPTH: usize = 32;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Vdf {
    Str(String),
    Map(Vec<(String, Vdf)>),
}

#[derive(Debug, PartialEq, Eq)]
enum Token {
    Str(String),
    Open,
    Close,
}

fn tokenize(text: &str) -> Vec<Token> {
    let mut tokens = Vec::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '{' => tokens.push(Token::Open),
            '}' => tokens.push(Token::Close),
            '"' => {
                let mut s = String::new();
                while let Some(c) = chars.next() {
                    match c {
                        '"' => break,
                        '\\' => match chars.next() {
                            Some('n') => s.push('\n'),
                            Some('t') => s.push('\t'),
                            Some(other) => s.push(other),
                            None => break,
                        },
                        other => s.push(other),
                    }
                }
                tokens.push(Token::Str(s));
            }
            '/' if chars.peek() == Some(&'/') => {
                for c in chars.by_ref() {
                    if c == '\n' {
                        break;
                    }
                }
            }
            c if c.is_whitespace() => {}
            c => {
                // Unquoted token: runs to whitespace, a brace or a quote.
                let mut s = String::from(c);
                while let Some(&next) = chars.peek() {
                    if next.is_whitespace() || matches!(next, '{' | '}' | '"') {
                        break;
                    }
                    s.push(next);
                    chars.next();
                }
                tokens.push(Token::Str(s));
            }
        }
    }
    tokens
}

type Tokens = std::iter::Peekable<std::vec::IntoIter<Token>>;

/// The entries of one group; `deeper` more may lie inside it.
fn parse_map(tokens: &mut Tokens, deeper: usize) -> Vec<(String, Vdf)> {
    let mut entries = Vec::new();
    while let Some(token) = tokens.next() {
        match token {
            Token::Close => break,
            Token::Open => {}
            Token::Str(key) => match tokens.next() {
                Some(Token::Str(value)) => entries.push((key, Vdf::Str(value))),
                Some(Token::Open) => match deeper.checked_sub(1) {
                    Some(deeper) => entries.push((key, Vdf::Map(parse_map(tokens, deeper)))),
                    None => skip_group(tokens),
                },
                Some(Token::Close) | None => break,
            },
        }
    }
    entries
}

/// Goes to the end of the group that was just opened.
fn skip_group(tokens: &mut Tokens) {
    let mut open = 1_usize;
    for token in tokens {
        match token {
            Token::Open => open += 1,
            Token::Close => open -= 1,
            Token::Str(_) => {}
        }
        if open == 0 {
            break;
        }
    }
}

/// Parse VDF text into its top-level entries. Lenient: an unbalanced file
/// yields what was read before the break, and groups that are too deep are
/// left out.
pub(super) fn parse_vdf(text: &str) -> Vec<(String, Vdf)> {
    parse_map(&mut tokenize(text).into_iter().peekable(), MAX_DEPTH)
}

pub(super) fn get<'a>(map: &'a [(String, Vdf)], key: &str) -> Option<&'a Vdf> {
    map.iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(key))
        .map(|(_, v)| v)
}

pub(super) fn get_str<'a>(map: &'a [(String, Vdf)], key: &str) -> Option<&'a str> {
    match get(map, key)? {
        Vdf::Str(s) => Some(s),
        Vdf::Map(_) => None,
    }
}
