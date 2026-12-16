//! `owncord-testserver` (dev).
//!
//! Owns: The real-server Docker harness and the scripted fake server used by
//! session and integration tests.
//!
//! Never: Never a normal dependency of a production crate (dev-dependencies
//! only).
//!
//! Layer rules: `docs/architecture.md` section 2.3 and 2.4.
