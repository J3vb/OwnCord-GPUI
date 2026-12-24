//! The line of the delete question that says which message it is about:
//! its text, or what is in it when it has none.

use owncord_client::downloads::shown_file_name;
use owncord_client::types::MessageRow;

use super::sticker::quoted;

/// How many files are named; the rest is "...".
const FILES: usize = 3;

/// What stands in `row`, whose text as one line is `text`: the text, a
/// sticker by its name, else the names of its files.
pub(super) fn says(row: &MessageRow, text: String) -> String {
    if let Some(sticker) = quoted(&row.content) {
        return sticker.to_string();
    }
    if !text.trim().is_empty() {
        return text;
    }
    let files = row.attachments.iter();
    let mut names: Vec<String> = files
        .take(FILES)
        .map(|a| shown_file_name(&a.filename))
        .collect();
    if row.attachments.len() > FILES {
        names.push("...".into());
    }
    names.join(", ")
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use owncord_client::types::Attachment;
    use owncord_viewmodel::fixtures;

    use super::*;

    fn row(content: &str, files: &[&str]) -> MessageRow {
        let mut row = (*fixtures::messages(1, 1)[0]).clone();
        row.content = Arc::from(content);
        row.attachments = files
            .iter()
            .map(|name| Attachment {
                id: (*name).into(),
                filename: (*name).into(),
                size: 1,
                mime_type: None,
                url: None,
                width: None,
                height: None,
                duration_ms: None,
                waveform: None,
            })
            .collect();
        row
    }

    #[test]
    fn a_message_without_text_is_named_by_what_is_in_it() {
        let said = |content: &str, files: &[&str]| says(&row(content, files), content.to_owned());
        assert_eq!(said("hello", &["a.png"]), "hello");
        assert_eq!(said("", &["cat.png"]), "cat.png");
        assert_eq!(said("", &["SPOILER_cat.png"]), "cat.png");
        assert_eq!(
            said(" ", &["a.png", "b.png", "c.png", "d.png"]),
            "a.png, b.png, c.png, ..."
        );
        assert_eq!(said("[Sticker: Wave]", &[]), "Sticker: Wave");
    }
}
