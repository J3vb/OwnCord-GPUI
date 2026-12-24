//! What the installed log writes to the disk: one bounded line per event
//! whatever a peer sends, and a panic's place without its value. One test,
//! because the log and the panic hook belong to the whole process.

use gpui::{AppContext as _, TestAppContext};
use owncord_app::process::logging::{LogSettings, init};
use owncord_app::process::panics;

/// Runs `work`, which panics, on a thread named `name`.
fn falls_over(name: &str, work: impl FnOnce() + Send + 'static) {
    let thread = std::thread::Builder::new().name(name.into());
    assert!(thread.spawn(work).is_ok_and(|t| t.join().is_err()));
}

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
    falls_over("worker", || panic!("no use for value: {CANARY}"));
    // As a card's handler that reaches the card through its screen (G-341).
    falls_over("reads", || {
        let mut cx = TestAppContext::single();
        let card = cx.new(|_| 0);
        card.update(&mut cx, |_, cx| _ = card.read(cx));
    });
    let read = line!() - 2;
    falls_over("updates", || {
        let mut cx = TestAppContext::single();
        let card = cx.new(|_| 0);
        card.update(&mut cx, |_, cx| card.update(cx, |card, _| *card = 1));
    });
    let updated = line!() - 2;
    tracing::info!("last");
    drop(guards);

    let text = std::fs::read_to_string(dir.join("client.log")).unwrap();
    // GPUI's test app says that it has no network.
    let ours = |line: &&str| !line.contains(" http_client: ");
    let lines: Vec<_> = text.lines().filter(ours).collect();
    assert_eq!(lines.len(), 5, "{text}");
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
    for (line, at) in [(lines[2], read), (lines[3], updated)] {
        assert!(line.contains("while it is already being updated"), "{line}");
        let place = format!("log_file.rs:{at}:");
        assert!(line.contains(&place), "{place} in {line}");
        // This program, and where in it.
        assert!(line.contains(" stack=\"log_file-"), "{line}");
        assert!(line.matches("+0x").count() > 5, "{line}");
    }
    assert!(lines[4].ends_with("last"));
    assert!(!text.contains(CANARY));
    assert_eq!(logs.kept.lines().len(), text.lines().count());
    std::fs::remove_dir_all(&tmp).unwrap();
}
