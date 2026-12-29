//! What is kept of a photo's XMP text: how to show its bright parts on a
//! screen that can (its HDR gain map).

/// The prefixes that describe a gain map, as the makers of these photos
/// write them.
const GAIN_MAP: [&[u8]; 3] = [b"hdrgm", b"HDRGainMap", b"Item"];

/// The longest value that is kept.
const MAX_VALUE: usize = 64;

/// `text` with spaces over all that does not describe a gain map. It keeps
/// its length: a file can state where things are.
pub(super) fn only_gain_map(text: &[u8]) -> Vec<u8> {
    let mut out = vec![b' '; text.len()];
    let mut keep = |from: usize, to: usize| {
        if let (Some(o), Some(t)) = (out.get_mut(from..to), text.get(from..to)) {
            o.copy_from_slice(t);
        }
    };
    let mut at = 0;
    // Whether the text at `at` belongs to an element about the gain map.
    let mut described = false;
    while let Some(open) = find(text, at, b'<') {
        if described && text.get(at..open).is_some_and(is_plain) {
            keep(at, open);
        }
        let Some(end) = tag_end(text, open) else {
            break;
        };
        at = end + 1;
        let tag = text.get(open + 1..end).unwrap_or_default();
        if tag.starts_with(b"!") || tag.starts_with(b"?") {
            continue;
        }
        let closes = tag.starts_with(b"/");
        let name_from = open + 1 + usize::from(closes);
        let name_to = name_end(text, name_from).min(end);
        keep(open, name_to);
        keep_attributes(text, name_to, end, &mut keep);
        let alone = tag.ends_with(b"/");
        keep(end - usize::from(alone), end + 1);
        let prefix = prefix(text.get(name_from..name_to).unwrap_or_default());
        if prefix != b"rdf" {
            described = !closes && !alone && GAIN_MAP.contains(&prefix);
        }
    }
    out
}

/// Keeps the attributes between `at` and `end` that say something about the
/// gain map, or that the text is no XMP without.
fn keep_attributes(text: &[u8], mut at: usize, end: usize, keep: &mut impl FnMut(usize, usize)) {
    while let Some(from) = (at..end).find(|i| text.get(*i).is_some_and(|b| is_name(*b))) {
        let name_to = name_end(text, from);
        let quote = (name_to..end).find(|i| matches!(text.get(*i), Some(b'"' | b'\'')));
        let Some((open, mark)) = quote.and_then(|q| Some((q, *text.get(q)?))) else {
            return;
        };
        let Some(close) = find(text, open + 1, mark).filter(|c| *c < end) else {
            return;
        };
        let name = text.get(from..name_to).unwrap_or_default();
        let value = text.get(open + 1..close).unwrap_or_default();
        let kept = match prefix(name) {
            b"xmlns" => value.iter().all(u8::is_ascii_graphic),
            b"rdf" => value.is_empty() || (name == b"rdf:parseType" && is_plain(value)),
            p => GAIN_MAP.contains(&p) && is_plain(value),
        };
        if kept {
            keep(from, close + 1);
        }
        at = close + 1;
    }
}

/// Whether `value` is short and a number, a size or a plain word.
fn is_plain(value: &[u8]) -> bool {
    value.len() <= MAX_VALUE
        && value
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || b.is_ascii_whitespace() || b"+-.,/".contains(b))
}

fn is_name(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b":_-.".contains(&b)
}

fn name_end(text: &[u8], from: usize) -> usize {
    let rest = text.get(from..).unwrap_or_default();
    from + rest.iter().take_while(|b| is_name(**b)).count()
}

/// What stands before the colon of `name`.
fn prefix(name: &[u8]) -> &[u8] {
    name.split(|b| *b == b':').next().unwrap_or_default()
}

fn find(text: &[u8], from: usize, what: u8) -> Option<usize> {
    let at = text.get(from..)?.iter().position(|b| *b == what)?;
    Some(from + at)
}

/// Where the tag that opens at `open` ends: a `>` outside quotes.
fn tag_end(text: &[u8], open: usize) -> Option<usize> {
    let mut quote = None;
    for (n, b) in text.get(open..)?.iter().enumerate() {
        match (quote, b) {
            (None, b'>') => return Some(open + n),
            (None, b'"' | b'\'') => quote = Some(*b),
            (Some(q), b) if q == *b => quote = None,
            _ => {}
        }
    }
    None
}
