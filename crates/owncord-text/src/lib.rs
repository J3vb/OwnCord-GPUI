//! `owncord-text` (L0).
//!
//! Owns: Message markup tokenizer and parser to `RichText`, mentions, custom
//! emoji tokens, timestamps, link classification, unicode sanitising (bidi,
//! zero-width, combining marks), file-name sanitising, the deep-link
//! grammar, the colours of code and the text of a file preview.
//!
//! Never: No rendering, no network, no backtracking regexes on user text.
//!
//! Layer rules: `docs/architecture/02-crates.md` section 2.3 and 2.4.
//!
//! Entry points: [`parse`] (message markup to [`RichText`]; [`parse_cut`] for
//! the start of a message that was cut), the [`link`]
//! policy, the deep-link grammar ([`deep_link`]), the plain-text
//! sanitiser ([`sanitize_plain`]), [`highlight`] and [`file_preview`].

#![cfg_attr(
    not(test),
    deny(clippy::indexing_slicing, clippy::arithmetic_side_effects)
)]

pub mod deep_link;
pub mod embed_link;
pub mod file_name;
pub mod file_preview;
pub mod format;
pub mod highlight;
pub mod link;
mod markup;
pub mod profile_input;
mod rich;
mod sanitize;
pub mod search;
pub mod shortcodes;
pub mod slash;
pub mod username_input;

pub use markup::{MAX_INBOUND_UNITS, parse, parse_cut, replace_invites, try_parse};
pub use rich::{
    Block, BlockKind, HeadingLevel, Link, LinkForm, ListMarker, MAX_BLOCKS, MAX_LIST_LEVEL,
    MAX_QUOTE_DEPTH, MAX_RUNS, RichText, RichTextError, RichTextParts, Run, RunKind, Style,
    TextRange, TimestampStyle,
};
pub use sanitize::{
    ELLIPSIS, FSI, PDI, PlainTextLimits, is_bidi_control, is_blank, is_direction_control,
    is_stacking_mark, is_zero_width, isolate, sanitize_plain,
};
