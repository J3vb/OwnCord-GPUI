//! What the installed log writes to the disk: one bounded line per event
//! whatever a peer sends, and a panic's place without its value. One test,
//! because the log and the panic hook belong to the whole process.

use owncord_app::process::logging::{LogSettings, init};
use owncord_app::process::panics;

#[test]
#[expect(clippy::disallowed_methods, reason = "reads what the log wrote")]
fn the_file_gets_bounded_lines_and_panics_without_their_value() {
    const CANARY: &str = "canary-5f1c";
    let tmp = std::env::temp_dir().join(format!("oc-log-file-{}", std::process::id()));
    let dir = tmp.join("logs");
    panics::install();
    let (logs, guards) = init(&LogSettings::default(), Some(&dir)).unwrap();
    assert!(logs.written);

    let peer = format!(
        "first\n2026-12-22T00:00:00Z ERROR fake\r\u{2028}{}",
        "x".repeat(3_000)
    );
    tracing::warn!(host = %peer, "odd reply");
    let failed = std::thread::Builder::new()
        .name("worker".into())
        .spawn(|| panic!("no use for value: {CANARY}"))
        .unwrap()
        .join();
    assert!(failed.is_err());
    tracing::info!("last");
    drop(guards);

    let text = std::fs::read_to_string(dir.join("client.log")).unwrap();
    let lines: Vec<_> = text.lines().collect();
    assert_eq!(lines.len(), 3, "{text}");
    assert!(
        lines[0].contains(" WARN log_file: odd reply host=first 2026"),
        "{}",
        lines[0]
    );
    assert!(lines[0].chars().count() < 2_100, "{}", lines[0].len());
    assert!(
        lines[1].contains("panic: no use for thread="),
        "{}",
        lines[1]
    );
    assert!(lines[1].contains("log_file.rs:"), "{}", lines[1]);
    assert!(lines[2].ends_with("last"));
    assert!(!text.contains(CANARY));
    assert_eq!(logs.kept.lines().len(), 3);
    std::fs::remove_dir_all(&tmp).unwrap();
}
