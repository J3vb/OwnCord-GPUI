//! `owncord-ui` (L4).
//!
//! Owns: The only importer of `gpui-kit`: component facade, theme tokens and
//! themes, UI text (`Text`), icons, overlay host, shared composite
//! components, window chrome.
//!
//! Never: Never calls `owncord-client` commands: it renders view models and
//! emits actions.
//!
//! Layer rules: `docs/architecture/02-crates.md` section 2.3 and 2.4.

pub mod avatar;
pub mod backdrop;
mod capped_rows;
mod card_arrow;
pub mod certificate;
mod channel_icon;
pub mod chrome;
mod clean;
pub mod code;
pub mod color_field;
pub mod components;
pub mod confirm;
pub mod crop;
pub mod cut_name;
pub mod destinations;
pub mod dialog;
mod drag;
mod edge;
pub mod errors;
pub mod finger;
pub mod fonts;
pub mod forum_tag;
pub mod held_picture;
pub mod import_card;
mod kept_text;
pub mod kit;
pub mod left_out;
mod link_stops;
mod list_focus;
pub mod logo;
pub mod message_list;
pub mod message_row;
pub mod moderation_words;
pub mod overlay;
mod player_icon;
pub mod popover;
pub mod qr;
pub mod rebind;
mod reveal;
pub mod rich_text;
mod room;
mod row_focus;
pub mod scroll_bar;
mod selectable;
pub mod server_icon;
pub mod server_marks;
pub mod sign_in;
mod span_tips;
pub mod status_end;
pub mod streamer;
pub mod tabs;
#[cfg(any(test, feature = "test-support"))]
pub mod testing;
pub mod text;
pub mod theme;
pub mod toast;
pub mod turning_ring;
pub mod virtual_rows;
pub mod voice;

pub use avatar::{Avatar, AvatarImages, AvatarPicture, Banner, play_on_hover};
pub use capped_rows::CappedRows;
pub use card_arrow::{ARROW, ArrowInk, ArrowSide, CardButton, card_arrow, card_ring};
pub use certificate::{CertPrompt, CertificateCard};
pub use channel_icon::ChannelIcon;
pub use components::{OnPerson, ProgressLine, file_icon, opens_person};
pub use confirm::{ConfirmDialog, OnChoice, Question, Quote, ask_remove_server};
pub use crop::{CropFrame, CropView};
pub use cut_name::{name_tooltip, name_width};
pub use destinations::DestinationRegistry;
pub use drag::{DragStep, follow_drag};
pub use edge::edge;
pub use kept_text::KeptAs;
pub use kit::{
    Button, ButtonKind, COMPOSER_MAX_ROWS, CheckBox, ComposerEditor, ComposerEvent, FieldEvent,
    MenuHandler, MenuItem, MenuKey, MenuMark, MenuSide, MenuTile, SliderField, TextField, Toggle,
};
pub use left_out::{LeftOut, left_out, word_button};
pub use link_stops::{PressLink, link_stops, pressed_at};
pub use list_focus::{ListFocus, Stops};
pub use logo::{AppIcon, KlipyMark, OcLogo};
pub use message_list::{
    EmptyState, MessageList, MessageListEvent, Page, RenderRow, RenderStart, empty_state,
};
pub use overlay::OverlayHost;
pub use owncord_text::{RichText, TimestampStyle, parse as parse_markup};
pub use player_icon::{PlayerIcon, player_icon};
pub use popover::popover;
pub use reveal::Reveal;
pub use rich_text::{
    BLOCK_ORDERS, EMOJI_EMS, EmojiFrames, EmojiPicture, JUMBO, Leaving, LinkOpen, NoResolve,
    OnAction, Resolve, RichAction, RichTextView, invite_text, is_jumbo, link_to_open, one_line,
    selected_in,
};
pub use room::room;
pub use row_focus::{
    RowFocus, RowHandle, focus_ring, focus_ring_in, pressable, pressable_on, stops, with_stops,
};
pub use server_icon::{ServerIcon, ServerPictures, listed_tile};
pub use server_marks::{AwaySign, Ground, ServerFace, away_mark, dimmed, unread_mark};
pub use text::{
    Key, Text, UserText, ago_text, device_text, language_name, region_text, relative_text,
    retention_text, tag_text, time_text, timestamp_text,
};
pub use theme::{Theme, ThemeTokens, over_picture, over_picture_button, parse_hex};
pub use toast::{Toast, ToastKind, dismiss as dismiss_toast};
pub use virtual_rows::VirtualRows;

/// Initialises the kit, the theme and the shared key bindings.
pub fn init(cx: &mut gpui::App) {
    kit::init(cx);
    overlay::bind_keys(cx);
    toast::init(cx);
}
