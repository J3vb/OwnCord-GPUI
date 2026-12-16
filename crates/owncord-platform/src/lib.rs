//! `owncord-platform` (L1).
//!
//! Owns: Thin OS adapters: keychain stores and sealed-file key storage,
//! owner-only file ACLs, single-instance lock and IPC, deep-link registration,
//! tray, global shortcut and input backends, idle sources, process and
//! media-session enumeration, autostart, taskbar badge, URL and file opening,
//! Mark-of-the-Web, process hardening, crash records, realtime thread limits.
//! The only crate allowed `unsafe` and OS API crates; every `unsafe` block
//! carries a `// SAFETY:` comment.
//!
//! Never: No policy or domain logic; each adapter is a small trait
//! implementation per OS.
//!
//! Layer rules: `docs/architecture.md` section 2.3 and 2.4.

#![deny(unsafe_op_in_unsafe_fn)]

// Layer edges from docs/architecture.md section 2.4, declared ahead of use
// so the layering compiles from day one; step 1 replaces these with real
// imports. `cargo xtask check-deps` keeps the edges inside the table.
use owncord_proto as _;
