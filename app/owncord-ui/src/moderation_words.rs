//! The words for what the server sends about moderation, shared by every
//! screen that shows it.

use owncord_client::moderation::ReportReason;

use crate::text::Key;

/// Why something was reported.
#[must_use]
pub fn reason_key(reason: ReportReason) -> Key {
    match reason {
        ReportReason::Spam => Key::ModReasonSpam,
        ReportReason::Harassment => Key::ModReasonHarassment,
        ReportReason::NsfwUnlabelled => Key::ModReasonAdult,
        ReportReason::Illegal => Key::ModReasonIllegal,
        ReportReason::Other | ReportReason::Unknown => Key::ModReasonOther,
    }
}

/// `text` as the server takes it: no control characters, so a line break is
/// a space.
#[must_use]
pub fn plain_line(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut broke = false;
    for c in text.trim().chars() {
        let control = c.is_control();
        if broke && (control || c == ' ') {
            continue;
        }
        broke = control;
        if !control {
            out.push(c);
        } else if !out.ends_with(' ') {
            out.push(' ');
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_break_is_sent_as_one_space() {
        assert_eq!(plain_line("  a\r\n\tb \n c\n"), "a b c");
        assert_eq!(plain_line("\n\n"), "");
    }
}
