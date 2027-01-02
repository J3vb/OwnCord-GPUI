//! The call as it is drawn: the call view with its bars and tiles, the
//! pictures in it, and the small player over the rest of the app.

use gpui::{App, Window};
use owncord_ui::Theme;
use owncord_viewmodel::{DmPane, ViewModels};

pub mod call_view;
pub(crate) mod dock;
mod fit;
pub(crate) mod focus;
mod full_layer;
mod full_screen;
pub(crate) mod mini;
mod own_share;
mod people;
pub(crate) mod plate;
pub(crate) mod stream_info;
pub mod surface;
pub mod tile;
mod tile_area;
mod tile_buttons;
mod tile_menu;
mod tile_volumes;
pub mod top_bar;
pub(crate) mod watching;
mod zoom;

/// Whether the panel of a DM's call shows the tiles in `window`: it has them
/// and there is room.
fn dm_tiles_shown(m: &ViewModels, window: &Window, cx: &App) -> bool {
    m.dm_tiles(cx).is_some_and(|pane| {
        let layout = Theme::of(cx).layout;
        layout.fits_dm_tiles(pane == DmPane::Popup, owncord_ui::room(window))
    })
}
