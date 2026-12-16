//! `owncord-text` (L0).
//!
//! Owns: Message markup tokenizer and parser to `RichText`, mentions, custom
//! emoji tokens, timestamps, link classification, unicode sanitising (bidi,
//! zero-width, combining marks), file-name sanitising and the deep-link
//! grammar.
//!
//! Never: No rendering, no network, no backtracking regexes on user text.
//!
//! Layer rules: `docs/architecture.md` section 2.3 and 2.4.

// Layer edges from docs/architecture.md section 2.4, declared ahead of use
// so the layering compiles from day one; step 1 replaces these with real
// imports. `cargo xtask check-deps` keeps the edges inside the table.
use owncord_proto as _;
