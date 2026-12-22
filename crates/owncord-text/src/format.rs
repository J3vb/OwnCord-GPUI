//! Markdown markers around a selection (Ctrl+B, Ctrl+I, Ctrl+U in the
//! composer). Port of `Client/src/features/messaging/markdownMarkers.ts`
//! (J3vb/OwnCord, AGPL-3.0).

use std::ops::Range;

/// The marker the shortcut letter `key` wraps the selection in.
pub fn marker_for(key: &str) -> Option<&'static str> {
    match key {
        "b" => Some("**"),
        "i" => Some("*"),
        "u" => Some("__"),
        _ => None,
    }
}

/// One edit of a field: `with` replaces `range`, then `select` is selected.
/// All are byte offsets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wrapped {
    /// What is replaced.
    pub range: Range<usize>,
    /// By what.
    pub with: String,
    /// The selection afterwards.
    pub select: Range<usize>,
}

/// Wraps `selection` of `value` in `marker`, or takes the markers off when
/// it is wrapped already (they may be inside or just outside the
/// selection). With nothing selected the caret ends up between them.
/// `None` when `selection` is not a range of `value`.
pub fn wrap(value: &str, selection: Range<usize>, marker: &str) -> Option<Wrapped> {
    let selected = value.get(selection.clone())?;
    let (before, after) = (value.get(..selection.start)?, value.get(selection.end..)?);
    let len = marker.len();

    // The inside must not hold the marker itself: a selection over several
    // wrapped spans only looks like one.
    let inner = (selected.strip_prefix(marker))
        .and_then(|s| s.strip_suffix(marker))
        .filter(|s| !s.is_empty() && !s.contains(marker));
    if let Some(inner) = inner {
        return Some(Wrapped {
            range: selection.clone(),
            with: inner.to_owned(),
            select: selection.start..selection.start.saturating_add(inner.len()),
        });
    }
    if before.ends_with(marker) && after.starts_with(marker) {
        // The `*` next to a word in `**word**` is half of a bigger marker:
        // a run exactly one marker longer is not this one, so it is wrapped.
        let ch = marker.chars().next()?;
        let left = before.chars().rev().take_while(|c| *c == ch).count();
        let right = after.chars().take_while(|c| *c == ch).count();
        let longer = len.saturating_mul(2);
        if left != longer && right != longer {
            let start = selection.start.saturating_sub(len);
            return Some(Wrapped {
                range: start..selection.end.saturating_add(len),
                with: selected.to_owned(),
                select: start..start.saturating_add(selected.len()),
            });
        }
    }
    let start = selection.start.saturating_add(len);
    Some(Wrapped {
        range: selection,
        with: format!("{marker}{selected}{marker}"),
        select: start..start.saturating_add(selected.len()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `[` and `]` are the selection.
    fn press(text: &str, marker: &str) -> String {
        let start = text.find('[').unwrap();
        let end = text.find(']').unwrap() - 1;
        let value = text.replace(['[', ']'], "");
        let w = wrap(&value, start..end, marker).unwrap();
        let mut out = value;
        out.replace_range(w.range, &w.with);
        out.insert(w.select.end, ']');
        out.insert(w.select.start, '[');
        out
    }

    #[test]
    fn a_marker_goes_around_the_selection_and_comes_off_again() {
        assert_eq!(press("a [word] b", "**"), "a **[word]** b");
        assert_eq!(press("a **[word]** b", "**"), "a [word] b");
        assert_eq!(press("a [**word**] b", "**"), "a [word] b");
        assert_eq!(press("caf\u{e9} []", "__"), "caf\u{e9} __[]__");
        assert_eq!(press("__[]__", "__"), "[]");
    }

    #[test]
    fn a_bigger_marker_and_two_spans_are_wrapped_not_torn() {
        assert_eq!(press("**[bold]**", "*"), "***[bold]***");
        assert_eq!(press("[**a** and **b**]", "**"), "**[**a** and **b**]**");
        assert_eq!(press("***[both]***", "*"), "**[both]**");
        assert_eq!(wrap("\u{e9}", 1..1, "*"), None, "inside a character");
    }
}
