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
//!
//! Step 1 ships the plain-text sanitiser ([`sanitize_plain`]) and the frozen
//! [`RichText`] AST; the markup parser is lane E. The deep-link grammar
//! is [`deep_link`].

#![cfg_attr(
    not(test),
    deny(clippy::indexing_slicing, clippy::arithmetic_side_effects)
)]

pub mod deep_link;
mod rich;
mod sanitize;

pub use rich::{
    Block, BlockKind, HeadingLevel, Link, LinkForm, ListMarker, MAX_BLOCKS, MAX_LIST_LEVEL,
    MAX_QUOTE_DEPTH, MAX_RUNS, RichText, RichTextError, RichTextParts, Run, RunKind, Style,
    TextRange, TimestampStyle,
};
pub use sanitize::{
    ELLIPSIS, FSI, PDI, PlainTextLimits, is_bidi_control, is_zero_width, isolate, sanitize_plain,
};
