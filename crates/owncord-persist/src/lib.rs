//! `owncord-persist` (L1).
//!
//! Owns: Data, cache and log directories; atomic writes (temp file, fsync,
//! rename, directory fsync); versioned JSON documents with migrations; the
//! sealed outbox/drafts file; the writer task with its own stop message; the
//! size-capped blob cache.
//!
//! Never: Does not know what the data means; no network.
//!
//! Layer rules: `docs/architecture.md` section 2.3 and 2.4.

// Layer edges from docs/architecture.md section 2.4, declared ahead of use
// so the layering compiles from day one; step 1 replaces these with real
// imports. `cargo xtask check-deps` keeps the edges inside the table.
use owncord_platform as _;
