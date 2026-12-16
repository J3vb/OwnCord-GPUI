//! `owncord-viewmodel` (L4).
//!
//! Owns: GPUI entities per domain slice, applying `Delta`s; presentation-
//! derived data per window (day dividers, author grouping, block filtering);
//! `Navigator` and `VisiblePanes`.
//!
//! Never: No widgets, no layout.
//!
//! Layer rules: `docs/architecture.md` section 2.3 and 2.4.

// Layer edges from docs/architecture.md section 2.4, declared ahead of use
// so the layering compiles from day one; step 1 replaces these with real
// imports. `cargo xtask check-deps` keeps the edges inside the table.
use owncord_bridge as _;
use owncord_client as _;
use owncord_text as _;
