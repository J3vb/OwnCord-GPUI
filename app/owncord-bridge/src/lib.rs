//! `owncord-bridge` (L4).
//!
//! Owns: The tokio `Runtime` as a GPUI global, `spawn_tokio` returning GPUI
//! tasks that abort on drop, the event pump and the coalescing mailbox,
//! shutdown sequencing.
//!
//! Never: No domain logic.
//!
//! Layer rules: `docs/architecture.md` section 2.3 and 2.4.
