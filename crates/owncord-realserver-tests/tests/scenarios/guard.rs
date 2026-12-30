//! Keeps the scenarios complete: what the client can ask of the server and
//! no scenario asks for fails here, in the normal test run.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// Client actions that never reach the server, or that another scenario
/// cannot drive without a second machine.
const NOT_A_SERVER_ACTION: &[&str] = &[
    "certificate_forgotten",
    // Why the connection was lost, as the session kept it.
    "last_drop",
    "keep_draft",
    "drafts",
    "retry_message",
    "discard_message",
    "set_voice_security",
    "peer_volumes_imported",
    "video",
    "set_peer_volume",
    "set_peer_muted",
    "set_shared_sound_muted",
    "peer_sound",
    "trusted_keys",
    "confirm_peer_key",
    "forget_peer_key",
    "take_voice_notices",
    // A join with a password takes the path of a join without one.
    "join_voice_with_password",
    "cancel_voice_join",
    // Shared sounds go through the media server; the interop tests hear them
    // there.
    "share_sound",
    "sound_apps",
    "set_shared_sound",
    "shared_sound",
    // The server hears of a shared screen once its pictures go out; the interop
    // tests share one through a real server.
    "desktop_picks_screen",
    "screen_previews",
    "screen_previews_show",
    "share_screen",
    "shareable_screens",
    // They speed up a reconnect; `retry_now` probes the socket when connected,
    // as `ping` of the connection test does.
    "retry_now",
    "woke",
    "resume_after_certificate",
    // The connection test calls it.
    "ping",
    // The microphone of the PC, for its test and the level in the settings.
    "retry_microphone",
    "test_microphone",
    "watch_microphone",
    // They read what this client holds, or what its PC tells it.
    "unsent_unwritten",
    "lacks_identity_key",
    "follow_network",
    "trim_site_files",
];

/// How the scenarios call the functions of a trait: by a receiver that says
/// which trait it is, as two of them have a `report` and an `appeal`.
const RECEIVERS: &[(&str, &str)] = &[
    ("AccountApi", "account"),
    ("AddPhoneApi", "phones"),
    ("GifsApi", "gifs"),
    ("MemberApi", "members()"),
    ("ModerationApi", "mods()"),
    ("SignOutApi", "sign_out"),
    ("StandingApi", "own()"),
    ("UploadsApi", "files"),
];

/// The functions of `SignInApi` are called for the app by these.
const SIGN_IN: &[(&str, &str)] = &[
    ("login", "sign_in("),
    ("verify_totp", ".verify("),
    ("register", "register("),
    ("recover", "recover("),
    ("current_user", "check_kept_session("),
];

/// The Rust files in `dir` and below.
fn sources(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            found.extend(sources(&path));
        } else if path.extension().is_some_and(|e| e == "rs") {
            found.push(path);
        }
    }
    found.sort();
    found
}

/// A Windows checkout ends its lines with CRLF (G-788).
fn read(path: &Path) -> String {
    let source = std::fs::read_to_string(path).unwrap();
    source.replace("\r\n", "\n")
}

/// The code of every scenario and of the harness, without comments and this
/// file, each chain of calls on one line.
fn scenarios() -> String {
    let tests = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    let main = read(&tests.join("realserver.rs"));
    let mut code = String::new();
    for path in sources(&tests) {
        let name = path.file_name().unwrap().to_str().unwrap();
        let of = path.parent().unwrap().file_name().unwrap();
        if of == "scenarios" {
            let listed = main.contains(&format!("#[path = \"scenarios/{name}\"]"));
            assert!(listed, "{name} is not a module of realserver.rs");
        }
        if name == "guard.rs" {
            continue;
        }
        for line in read(&path).lines().map(str::trim) {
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
    let whole = |(at, _)| !(call.starts_with(in_name) && code[..at].ends_with(in_name));
    code.match_indices(call).any(whole)
}

/// The name of the function that starts on `line`, after one of `starts`.
fn function<'a>(line: &'a str, starts: &[&str]) -> Option<&'a str> {
    let rest = starts.iter().find_map(|s| line.strip_prefix(s))?;
    rest.split(['(', '<']).next()
}

/// What `head`, the first line of an item, holds up to its closing bracket.
fn body<'a>(source: &'a str, head: &str) -> Option<&'a str> {
    let (_, rest) = source.split_once(head)?;
    Some(rest.split_once("\n}\n")?.0)
}

/// The functions of the client's API traits, as `Trait::function`, that no
/// scenario calls.
fn uncalled_api(code: &str, client: &Path) -> BTreeSet<String> {
    let mut missing = BTreeSet::new();
    let mut traits = BTreeSet::new();
    for source in sources(client).iter().map(|p| read(p)) {
        for line in source.lines() {
            let name = line.strip_prefix("pub trait ");
            let name = name.and_then(|rest| rest.split([':', ' ', '<']).next());
            let Some(name) = name.filter(|n| n.ends_with("Api")) else {
                continue;
            };
            traits.insert(name.to_owned());
            for line in body(&source, line).unwrap().lines() {
                let Some(f) = function(line, &["    fn ", "    async fn "]) else {
                    continue;
                };
                let receiver = RECEIVERS.iter().find(|(of, _)| *of == name);
                let through = SIGN_IN.iter().find(|(of, _)| *of == f);
                let call = match (receiver, through) {
                    (Some((_, receiver)), _) => format!("{receiver}.{f}("),
                    (None, Some((_, call))) if name == "SignInApi" => (*call).to_owned(),
                    _ => panic!("say above how the scenarios call {name}::{f}"),
                };
                let f = format!("{name}::{f}");
                if !calls(code, &call) && !NOT_A_SERVER_ACTION.contains(&&*f) {
                    missing.insert(f);
                }
            }
        }
    }
    let known = RECEIVERS.iter().map(|(name, _)| *name);
    let known: BTreeSet<String> = known.chain(["SignInApi"]).map(str::to_owned).collect();
    assert_eq!(traits, known, "the API traits of the client");
    missing
}

/// The commands of `ClientHandle` that no scenario gives.
fn uncalled_commands(code: &str, client: &Path) -> BTreeSet<String> {
    let mut missing = BTreeSet::new();
    let whole = client.join("client.rs");
    let files = sources(client).into_iter().filter(|p| *p != whole);
    let files: Vec<String> = files.map(|p| read(&p)).collect();
    let impls = files
        .iter()
        .flat_map(|f| f.split("\nimpl ClientHandle {\n").skip(1));
    let impls: Vec<&str> = impls.map(|i| i.split("\n}\n").next().unwrap()).collect();
    assert!(impls.len() > 5, "the commands moved");
    for commands in impls {
        for line in commands.lines() {
            let Some(name) = function(line, &["    pub fn ", "    pub async fn "]) else {
                continue;
            };
            if !code.contains(&format!(".{name}(")) && !NOT_A_SERVER_ACTION.contains(&name) {
                missing.insert(name.to_owned());
            }
        }
    }
    // Most of `client.rs` never reaches the server; what gives the session a
    // command does.
    let source = read(&whole);
    for part in source.split("\n    pub ").skip(1) {
        let name = function(part, &["fn ", "async fn "]);
        let text = part.split_once("\n    }\n").map_or(part, |(text, _)| text);
        let Some(name) = name.filter(|_| text.contains("SessionCommand::")) else {
            continue;
        };
        if !code.contains(&format!(".{name}(")) && !NOT_A_SERVER_ACTION.contains(&name) {
            missing.insert(name.to_owned());
        }
    }
    missing
}

/// The variants of the core's action enums that no scenario sends.
fn unsent_actions(code: &str, core: &Path) -> BTreeSet<String> {
    let mut missing = BTreeSet::new();
    let core: Vec<String> = sources(core).iter().map(|p| read(p)).collect();
    for name in [
        "MessageAction",
        "CallAction",
        "ForwardAction",
        "PollAction",
        "ThreadAction",
    ] {
        let head = format!("pub enum {name} {{\n");
        let body = core.iter().find_map(|source| body(source, &head));
        for line in body.unwrap_or_else(|| panic!("no enum {name}")).lines() {
            let Some(variant) = line.strip_prefix("    ") else {
                continue;
            };
            if !variant.starts_with(|c: char| c.is_ascii_uppercase()) {
                continue;
            }
            let variant = variant.split([' ', ',', '(', '{']).next();
            let variant = format!("{name}::{}", variant.unwrap());
            if !code.contains(&variant) {
                missing.insert(variant);
            }
        }
    }
    missing
}

#[test]
fn every_action_has_a_scenario() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let (client, core) = ("owncord-client/src", "owncord-core/src");
    let code = scenarios();
    let mut missing = uncalled_commands(&code, &crates.join(client));
    missing.extend(uncalled_api(&code, &crates.join(client)));
    missing.extend(unsent_actions(&code, &crates.join(core)));
    assert!(missing.is_empty(), "no scenario for {missing:?}");
}
