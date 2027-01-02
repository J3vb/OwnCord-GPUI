//! The fixed sizes of the shell, and what of it fits in a window.
//!
//! Values ported from J3vb/OwnCord (AGPL-3.0): `Client/src/styles/tokens.css`.

use gpui::{Pixels, Size, px};

/// Fixed layout sizes of the shell.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Layout {
    /// A finger works the app: what it presses is at least [`super::FINGER`].
    pub touch: bool,
    /// The top bar's first row: name, search, window buttons
    /// (`--deck-top-min`).
    pub top_bar_height: Pixels,
    /// Its second row, with the server tabs (`.deck-server-tabs`).
    pub tab_row_height: Pixels,
    /// The space around the panels and between them (`--deck-gap`).
    pub frame_gap: Pixels,
    /// Left sidebar (`.unified-sidebar` in `sidebar.css`).
    pub sidebar_width: Pixels,
    /// Right member list (`--sidebar-width`).
    pub member_list_width: Pixels,
    /// Channel and server headers (`--header-height`).
    pub header_height: Pixels,
    /// The bottom bar with the user bar and DM tabs (`--deck-status-min`).
    pub bottom_bar_height: Pixels,
    /// Message avatar (`--avatar-size`).
    pub avatar_size: Pixels,
    /// Left edge of message text (`--message-content-left`).
    pub message_content_left: Pixels,
    /// Right padding of message rows (`--message-content-right`).
    pub message_content_right: Pixels,
    /// Space above the first row of a group (`--message-group-spacing`).
    pub message_group_spacing: Pixels,
    /// Sign-in form width (`.form-container` max-width).
    pub form_width: Pixels,
}

/// Below this window width there are no DM tabs and no popup.
pub const DM_POPUP_FROM: Pixels = px(800.);
/// The least height of the panel of a DM's call that has the tiles.
pub const DM_TILES_H: Pixels = px(160.);
/// What that panel leaves to the header, the composer and a few messages.
const DM_CHAT_H: Pixels = px(250.);

impl Layout {
    /// Whether a window of `size` has no row for the server tabs: a button in
    /// the first row lists them there (`Client/src/styles/app/server-tabs.css`,
    /// the fold).
    #[must_use]
    pub fn folds_tabs(&self, size: Size<Pixels>) -> bool {
        size.width <= px(640.) || size.height <= px(499.) || self.phone(size)
    }

    /// The height above the panels in a window of `size`: the top bar and
    /// the gap.
    #[must_use]
    pub fn above_panels(&self, size: Size<Pixels>) -> Pixels {
        let tabs = if self.folds_tabs(size) {
            Pixels::ZERO
        } else {
            self.tab_row_height
        };
        self.top_bar_height + tabs + self.frame_gap
    }

    /// The height that the panel of a DM's call may have in a window of `size`:
    /// what the header, the composer and a few messages leave.
    #[must_use]
    pub fn dm_call_room(&self, size: Size<Pixels>) -> Pixels {
        size.height - self.above_panels(size) - self.below_panels() - DM_CHAT_H
    }

    /// Whether the tiles of a DM's call have room in a window of `size`: in the
    /// `popup`, or above the main pane's messages.
    #[must_use]
    pub fn fits_dm_tiles(&self, popup: bool, size: Size<Pixels>) -> bool {
        if popup {
            size.width >= DM_POPUP_FROM
        } else {
            self.dm_call_room(size) >= DM_TILES_H
        }
    }

    /// The height under the panels: the gap and the bottom bar.
    #[must_use]
    pub fn below_panels(&self) -> Pixels {
        self.frame_gap + self.bottom_bar_height
    }
}
