//! `owncord-ui` (L4).
//!
//! Owns: The only importer of `gpui-kit`: component facade, theme tokens and
//! themes, i18n catalogs and `Text`, icons, overlay host, shared composite
//! components, keymap and action registry.
//!
//! Never: Never calls `owncord-client` commands: it renders view models and
//! emits actions.
//!
//! Layer rules: `docs/architecture.md` section 2.3 and 2.4.

// Layer edges from docs/architecture.md section 2.4, declared ahead of use
// so the layering compiles from day one; step 1 replaces these with real
// imports. `cargo xtask check-deps` keeps the edges inside the table.
use owncord_bridge as _;
use owncord_client as _;
use owncord_text as _;
use owncord_viewmodel as _;
