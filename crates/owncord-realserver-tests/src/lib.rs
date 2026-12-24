//! `owncord-realserver-tests` (dev).
//!
//! Owns: the real-server scenarios (`docs/architecture/12-testing.md` section 12,
//! integration row; step-1 table, `owncord-client` row). The same
//! `owncord-client` that the app uses runs against the OwnCord server built
//! at the commit pinned in `crates/owncord-proto/schema/OWNCORD_COMMIT`:
//! sign-in with and without TOTP, the TLS pin flow, fan-out between two
//! clients, resume after a cut TCP connection, call ownership across two
//! devices of one user, and teardown with an in-flight `voice_token`.
//!
//! Every test is `#[ignore]`d: it needs the server binary named by
//! `OWNCORD_SERVER_BIN`. `scripts/realserver.sh test` builds it and runs
//! them; each test starts its own server in a fresh directory and seeds it
//! through the server's own first-run setup and REST API.
//!
//! Never: a dependency of any crate; this library is empty, the scenarios
//! live in `tests/`.
//!
//! Layer rules: `docs/architecture/02-crates.md` section 2.3 and 2.4.
