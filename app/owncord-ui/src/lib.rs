//! `owncord-ui` (L4).
//!
//! Owns: The only importer of `gpui-kit`: component facade, theme tokens and
//! themes, UI text (`Text`), icons, overlay host, shared composite
//! components, window chrome.
//!
//! Never: Never calls `owncord-client` commands: it renders view models and
//! emits actions.
//!
//! Layer rules: `docs/architecture.md` section 2.3 and 2.4.

pub mod certificate;
pub mod chrome;
pub mod components;
pub mod confirm;
pub mod destinations;
pub mod import_card;
pub mod kit;
pub mod logo;
pub mod message_list;
pub mod overlay;
pub mod rich_text;
pub mod server_icon;
#[cfg(feature = "test-support")]
pub mod testing;
pub mod text;
pub mod theme;

pub use certificate::{CertPrompt, CertificateCard};
pub use confirm::{ConfirmDialog, OnChoice};
pub use destinations::DestinationRegistry;
pub use kit::{
    Button, ButtonKind, COMPOSER_MAX_ROWS, CheckBox, ComposerEditor, ComposerEvent, FieldEvent,
    MenuItem, TextField,
};
pub use logo::OcLogo;
pub use message_list::{
    Anchor, EmptyState, MessageList, MessageListEvent, RenderRow, RenderStart, empty_state,
};
pub use overlay::OverlayHost;
pub use owncord_text::{RichText, TimestampStyle};
pub use rich_text::{
    LinkOpen, NoResolve, OnAction, Resolve, RichAction, RichTextView, link_to_open,
};
pub use server_icon::{ServerIcon, ServerPictures};
pub use text::{Key, Text, UserText};
pub use theme::{Theme, ThemeTokens, parse_hex};

/// Initialises the kit, the theme and the shared key bindings.
pub fn init(cx: &mut gpui::App) {
    kit::init(cx);
    overlay::bind_keys(cx);
}

// Layer edges from docs/architecture.md section 2.4 not used yet; their
// lanes replace these with real imports.
use owncord_bridge as _;
