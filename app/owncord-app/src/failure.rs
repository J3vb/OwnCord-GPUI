//! A start that fails says so (the current client's "OwnCord failed to
//! start"): in a plain system message, because there is no window yet.

use std::path::Path;

use owncord_client::logs::CLIENT_LOG;
use owncord_client::platform::show_message;
use owncord_ui::text::{Key, Text};

fn words(reason: &str, logs: Option<&Path>) -> String {
    match logs {
        Some(dir) => format!(
            "{reason}\n\n{}",
            Text::new(Key::StartFailedLog)
                .arg(
                    "path",
                    dir.join(format!("{CLIENT_LOG}.log")).display().to_string()
                )
                .resolve()
        ),
        None => reason.to_owned(),
    }
}

/// Shows `reason`, and where the log in the folder `logs` is, and waits
/// until the user closes it.
pub fn show(reason: &str, logs: Option<&Path>) {
    show_message(
        &Text::new(Key::StartFailedTitle).resolve(),
        &words(reason, logs),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_message_names_the_log_file_when_there_is_one() {
        assert_eq!(words("No runtime", None), "No runtime");
        let shown = words("No runtime", Some(Path::new("logs")));
        assert!(shown.starts_with("No runtime\n\n"), "{shown}");
        assert!(shown.contains("client.log"), "{shown}");
    }
}
