//! `DecodeError` (docs/architecture/06-errors.md section 6.1): `{ kind, path, reason }`
//! and never any payload content. serde_json's own messages quote the value
//! that failed ("invalid type: string \"...\""), so they are reduced to a
//! category here and the field path is kept instead.

use serde::de::DeserializeOwned;
use std::fmt;

/// Longest field path kept in an error; longer paths are cut.
const MAX_PATH_LEN: usize = 128;

/// What went wrong while decoding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecodeErrorKind {
    /// The text is not JSON, or ends early.
    Syntax,
    /// JSON with the wrong shape: a missing field, a wrong type, a bad value.
    Shape,
    /// Nesting deeper than the parser's recursion limit.
    TooDeep,
    /// The text is larger than the limit for its kind.
    TooLarge,
    /// The frame's type does not match the payload type asked for.
    WrongType,
    /// A value could not be encoded (outbound only).
    Encode,
}

/// A frame or payload that could not be decoded. Carries the message type,
/// the field path and a category; never the content (LOG-1, LOG-3).
#[derive(Clone, PartialEq, Eq, thiserror::Error)]
#[error("could not decode {what} at `{path}`: {kind:?}")]
pub struct DecodeError {
    what: String,
    kind: DecodeErrorKind,
    path: String,
}

impl DecodeError {
    /// An error for `what` (a message type or "envelope") at `path`.
    pub fn new(what: &str, kind: DecodeErrorKind, path: &str) -> Self {
        Self {
            what: truncate(what),
            kind,
            path: truncate(path),
        }
    }

    /// The category.
    pub fn kind(&self) -> DecodeErrorKind {
        self.kind
    }

    /// The message type or document that failed.
    pub fn what(&self) -> &str {
        &self.what
    }

    /// The field path (`user.id`, `channels[3].type`), or empty.
    ///
    /// Map keys appear in the path verbatim (`settings.<key>.x`). Today's
    /// payloads key maps only by ids and schema names; a future payload with
    /// a map keyed by user content must redact those keys here before the
    /// path is logged (LOG-1).
    pub fn path(&self) -> &str {
        &self.path
    }
}

impl fmt::Debug for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DecodeError")
            .field("what", &self.what)
            .field("kind", &self.kind)
            .field("path", &self.path)
            .finish()
    }
}

fn truncate(s: &str) -> String {
    let mut end = s.len().min(MAX_PATH_LEN);
    while !s.is_char_boundary(end) {
        end = end.saturating_sub(1);
    }
    s.get(..end).unwrap_or_default().to_string()
}

/// Decodes `text` as `T`, with serde_json's recursion limit on, mapping any
/// failure to a content-free [`DecodeError`].
pub(crate) fn decode_str<'de, T: serde::Deserialize<'de>>(
    what: &str,
    text: &'de str,
) -> Result<T, DecodeError> {
    let mut de = serde_json::Deserializer::from_str(text);
    let value = serde_path_to_error::deserialize(&mut de).map_err(|err| {
        let path = err.path().to_string();
        let kind = classify(err.inner());
        DecodeError::new(what, kind, &path)
    })?;
    de.end()
        .map_err(|_| DecodeError::new(what, DecodeErrorKind::Syntax, ""))?;
    Ok(value)
}

/// Decodes an owned value (REST bodies, documents).
pub fn decode_json<T: DeserializeOwned>(what: &str, text: &str) -> Result<T, DecodeError> {
    decode_str(what, text)
}

fn classify(err: &serde_json::Error) -> DecodeErrorKind {
    use serde_json::error::Category;
    match err.classify() {
        Category::Syntax | Category::Eof | Category::Io => {
            // The recursion limit is reported as a syntax error.
            if err.to_string().starts_with("recursion limit exceeded") {
                DecodeErrorKind::TooDeep
            } else {
                DecodeErrorKind::Syntax
            }
        }
        Category::Data => DecodeErrorKind::Shape,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, serde::Deserialize)]
    struct T {
        a: Inner,
    }
    #[derive(Debug, serde::Deserialize)]
    struct Inner {
        n: i64,
    }

    #[test]
    fn errors_name_the_path_but_never_the_value() {
        let err = decode_json::<T>("t", r#"{"a":{"n":"secret-sentinel"}}"#).unwrap_err();
        assert_eq!(err.kind(), DecodeErrorKind::Shape);
        assert_eq!(err.path(), "a.n");
        let shown = format!("{err} {err:?}");
        assert!(!shown.contains("secret-sentinel"), "{shown}");
    }

    #[test]
    fn valid_input_decodes() {
        let t = decode_json::<T>("t", r#"{"a":{"n":7}}"#).unwrap();
        assert_eq!(t.a.n, 7);
    }

    #[test]
    fn categories() {
        assert_eq!(
            decode_json::<T>("t", "{").unwrap_err().kind(),
            DecodeErrorKind::Syntax
        );
        assert_eq!(
            decode_json::<T>("t", r#"{"a":{"n":1}} x"#)
                .unwrap_err()
                .kind(),
            DecodeErrorKind::Syntax
        );
        let deep = format!("{}{}", "[".repeat(500), "]".repeat(500));
        assert_eq!(
            decode_json::<serde_json::Value>("t", &deep)
                .unwrap_err()
                .kind(),
            DecodeErrorKind::TooDeep
        );
    }

    #[test]
    fn long_paths_are_cut_on_a_char_boundary() {
        let what = "é".repeat(200);
        let err = DecodeError::new(&what, DecodeErrorKind::Shape, &what);
        assert!(err.what().len() <= MAX_PATH_LEN);
        assert!(err.path().len() <= MAX_PATH_LEN);
    }
}
