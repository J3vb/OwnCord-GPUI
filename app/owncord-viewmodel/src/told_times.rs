//! The `<t:unix:style>` tokens in a line of plain words, said as times.

use owncord_text::{RunKind, TimestampStyle};

/// How a time token starts.
const TIME: &str = "<t:";

/// `line` with each time token as `say` puts it; what is no time stays.
pub fn told_times<S: AsRef<str>>(line: String, say: impl Fn(i64, TimestampStyle) -> S) -> String {
    if !line.contains(TIME) {
        return line;
    }
    let mut out = String::with_capacity(line.len());
    let mut rest = line.as_str();
    while let Some((before, after)) = rest.split_once(TIME) {
        out.push_str(before);
        let told = (after.split_once('>')).and_then(|(t, tail)| Some((time_of(t)?, tail)));
        if let Some(((unix, style), tail)) = told {
            out.push_str(say(unix, style).as_ref());
            rest = tail;
        } else {
            out.push_str(TIME);
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

/// The time of the token around `inner`, when it is one.
fn time_of(inner: &str) -> Option<(i64, TimestampStyle)> {
    let rich = owncord_text::parse(&format!("{TIME}{inner}>"));
    rich.runs().iter().find_map(|run| match run.kind {
        RunKind::Timestamp { unix, style } => Some((unix, style)),
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn told(line: &str) -> String {
        told_times(line.to_owned(), |unix, style| format!("[{unix} {style:?}]"))
    }

    #[test]
    fn times_are_told_and_the_rest_stays() {
        assert_eq!(
            told("a <t:1700000000:R>, <t:5:t> b"),
            "a [1700000000 Relative], [5 ShortTime] b"
        );
        for same in ["none", "<t:x> 1 > 0", "cut off <t:17000", "<t:5:Q>"] {
            assert_eq!(told(same), same);
        }
    }
}
