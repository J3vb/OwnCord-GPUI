//! The end-to-end run as one ignored test, for `cargo test -- --ignored`:
//! it starts `harness/run.sh`, which builds and starts everything else (the
//! OwnCord server, LiveKit, the web client's browser) and runs the cases of
//! `harness/interop.spec.ts` against this crate's `interop_peer`.
//!
//! `.github/workflows/interop.yml` runs the script directly. A plain
//! `cargo test --workspace` skips this test, so it needs no server.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

use std::path::Path;
use std::process::Command;

#[test]
// ast-grep-ignore: ignored-test (the interop job runs it)
#[ignore = "needs OWNCORD_INTEROP_SRC (OwnCord at the pinned commit), Go, Node 26 and a browser"]
fn the_real_stack_and_the_current_client_hear_each_other() {
    let src = std::env::var("OWNCORD_INTEROP_SRC").expect(
        "OWNCORD_INTEROP_SRC: an OwnCord checkout at crates/owncord-proto/schema/OWNCORD_COMMIT",
    );
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("harness/run.sh");
    let status = Command::new("bash")
        .arg(script)
        .arg(src)
        .arg(env!("CARGO_BIN_EXE_interop_peer"))
        .status()
        .expect("bash is needed to run harness/run.sh");
    assert!(status.success(), "the interop run failed: {status}");
}
