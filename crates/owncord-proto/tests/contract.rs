//! Protocol contract tests (docs/architecture.md sections 5.4 and 12):
//! fixture decode, c2s key sets, type flips, the coverage baseline, and the
//! single pinned OwnCord commit.
//!
//! Fixtures are OwnCord's frozen epoch-2 wire transcripts, copied unedited
//! into `fixtures/epoch-2/`. Their placeholders (`"<id:number>"`, ...) are
//! replaced by values of the stated JSON type before decoding.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: helpers outside #[test] fns in an integration test; clippy.toml allows these in tests"
)]

use owncord_proto::OWNCORD_COMMIT;
use owncord_proto::payloads::Pong;
use std::path::PathBuf;

#[path = "contract/client_frames.rs"]
mod client_frames;
#[path = "contract/fields.rs"]
mod fields;
#[path = "contract/fixtures.rs"]
mod fixtures;
#[path = "contract/server_frames.rs"]
mod server_frames;

use fixtures::{DIR, decode_as, fixtures};

#[test]
fn owncord_parse_is_pinned_to_the_schema_commit() {
    let manifest = std::fs::read_to_string(PathBuf::from(DIR).join("../../Cargo.toml")).unwrap();
    let line = manifest
        .lines()
        .find(|l| l.starts_with("owncord-parse"))
        .expect("owncord-parse in [workspace.dependencies]");
    assert!(
        line.contains(&format!("rev = \"{OWNCORD_COMMIT}\"")),
        "owncord-parse rev differs from schema/OWNCORD_COMMIT: {line}"
    );
    let commit = std::fs::read_to_string(PathBuf::from(DIR).join("schema/OWNCORD_COMMIT")).unwrap();
    assert_eq!(commit.trim(), OWNCORD_COMMIT);
}

#[test]
fn ping_pong_round() {
    let frames = fixtures();
    assert!(
        frames
            .iter()
            .any(|f| f.dir == "c2s" && f.frame["type"] == "ping")
    );
    let pong = frames
        .iter()
        .find(|f| f.dir == "s2c" && f.frame["type"] == "pong")
        .unwrap();
    assert!(decode_as::<Pong>(&pong.frame).is_ok());
}
