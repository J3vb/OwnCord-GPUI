//! Keeps these tests complete: an action of a screen that no test here calls
//! on the app's own code fails here.

use std::path::{Path, PathBuf};

/// What no test here can call, or where nothing would be seen of it.
const NOT_CALLED: &[&str] = &[
    // They answer for a window of the system; a test's window is none.
    "CallActions::can_keep_above",
    "CallActions::keep_above",
    "CallActions::start_move",
    "CallActions::window_is_on",
    // It asks the desktop of the computer the test runs on.
    "CallActions::keep_display_on",
    // They read and change the start-up apps and the notification switch of
    // the computer the test runs on.
    "SettingsActions::launch_at_login",
    "SettingsActions::set_launch_at_login",
    "SettingsActions::notifications_allowed",
    // It needs a PC without a password store: `tests/identity_ask.rs` calls
    // it there.
    "ChatActions::keep_identity_key",
];

/// How the tests call the methods of a trait: by a receiver that says which
/// trait it is, as several of them have a `call` or a `log_out`.
const RECEIVERS: &[(&str, &str)] = &[
    ("CallActions", "call"),
    ("ChatActions", "chat"),
    ("ForumActions", "forums"),
    ("MemberActions", "mods"),
    ("ModerationActions", "mods"),
    ("NoticeActions", "mods"),
    ("ProfileActions", "people"),
    ("SettingsActions", "settings"),
    ("StandingActions", "mods"),
];

/// The Rust files in `dir`.
#[expect(clippy::disallowed_methods, reason = "reads the sources")]
fn sources(dir: &str) -> Vec<(PathBuf, String)> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join(dir);
    let paths = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path());
    let rust = paths.filter(|p| p.extension().is_some_and(|e| e == "rs"));
    // A Windows checkout ends its lines with CRLF (G-788).
    let read = |p: &PathBuf| std::fs::read_to_string(p).unwrap().replace("\r\n", "\n");
    rust.map(|p| (p.clone(), read(&p))).collect()
}

/// The code of the tests without comments, each chain of calls on one line.
fn tests() -> String {
    let mut code = String::new();
    for (path, source) in sources("tests/wired") {
        if path.ends_with("guard.rs") {
            continue;
        }
        for line in source.lines().map(str::trim) {
            if line.starts_with("//") {
                continue;
            }
            if !line.starts_with('.') {
                code.push('\n');
            }
            code.push_str(line);
        }
    }
    code
}

/// `code` has `call`, and not as the end of a longer name.
fn calls(code: &str, call: &str) -> bool {
    let in_name = |c: char| c.is_alphanumeric() || c == '_';
    (code.match_indices(call)).any(|(at, _)| !code[..at].ends_with(in_name))
}

/// The methods of every `impl ...Actions for Client...`, as
/// `Trait::method`, with the call to look for.
fn methods() -> Vec<(String, String)> {
    let mut found = Vec::new();
    for (_, source) in sources("src/actions") {
        for part in source.split("\nimpl ").skip(1) {
            let Some((name, _)) = part
                .split_once(" for Client")
                .filter(|(name, _)| name.ends_with("Actions"))
            else {
                continue;
            };
            let receiver = RECEIVERS.iter().find(|(of, _)| *of == name);
            let (_, receiver) = receiver.unwrap_or_else(|| panic!("no receiver for {name}"));
            let (body, _) = part.split_once("\n}\n").unwrap();
            for line in body.lines() {
                if let Some(rest) = line.strip_prefix("    fn ") {
                    let method = rest.split(['(', '<']).next().unwrap();
                    let call = format!("{receiver}.{method}(");
                    found.push((format!("{name}::{method}"), call));
                }
            }
        }
    }
    found
}

#[test]
fn every_action_of_a_screen_is_called() {
    let (code, methods) = (tests(), methods());
    for (of, _) in RECEIVERS {
        let of = format!("{of}::");
        assert!(methods.iter().any(|(m, _)| m.starts_with(&of)), "{of}");
    }
    let named = |m: &str| NOT_CALLED.contains(&m);
    for name in NOT_CALLED {
        assert!(methods.iter().any(|(m, _)| m == name), "{name} is gone");
    }
    let missing = methods
        .iter()
        .filter(|(m, call)| calls(&code, call) == named(m));
    let missing: Vec<&String> = missing.map(|(m, _)| m).collect();
    assert!(
        missing.is_empty(),
        "not called, or called and an exception: {missing:?}"
    );
}
