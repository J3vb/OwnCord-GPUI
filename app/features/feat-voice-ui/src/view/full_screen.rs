//! A tile over the whole screen: the key and the button that show it, and
//! how it ends.

use gpui::App;
use gpui::{
    Context, ElementId, InteractiveElement as _, IntoElement, ParentElement as _, Styled as _,
    Window, anchored, deferred, div, point, px,
};
use owncord_client::types::VideoSource;
use owncord_ui::kit::FocusTrapElement as _;
use owncord_viewmodel::TileKey;

use super::call_view::CallView;
use super::tile::tile_id;

/// A tile over the whole screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Full {
    pub(super) on: VideoSource,
    /// The window filled the screen before.
    pub(super) was: bool,
}

impl CallView {
    /// The tile over the whole screen.
    pub fn full_screen(&self) -> Option<VideoSource> {
        self.full.map(|f| f.on)
    }

    /// Shows `source` over the whole screen, or ends that.
    pub fn toggle_full_screen(
        &mut self,
        source: VideoSource,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.full.is_some() {
            self.leave_full_screen(window, cx);
        } else if self.surfaces.contains_key(&source) {
            let was = window.is_fullscreen();
            if !was {
                window.toggle_fullscreen();
            }
            self.full = Some(Full { on: source, was });
            self.keys_from_map(source, self.layer.clone(), cx);
            if !self.keys_to_tile(source, window, cx) {
                window.focus(&self.layer, cx);
            }
        }
        self.sync(window, cx);
    }

    pub(super) fn leave_full_screen(&mut self, window: &mut Window, cx: &mut App) {
        let Some(full) = self.full.take() else {
            return;
        };
        self.keys_from_map(full.on, self.focus.clone(), cx);
        // What had the keyboard goes with the layer.
        if self.layer.contains_focused(window, cx)
            && !(self.surfaces.contains_key(&full.on) && self.keys_to_tile(full.on, window, cx))
        {
            window.focus(&self.focus, cx);
        }
        // The user may have left it already with the window's own key.
        if !full.was && window.is_fullscreen() {
            window.toggle_fullscreen();
        }
    }

    /// A dialog that opened has the focus: it must not sit under the video.
    pub(super) fn end_full_screen_without_focus(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.full.is_some()
            && window.is_window_active()
            && !self.focus.contains_focused(window, cx)
        {
            self.leave_full_screen(window, cx);
            self.sync(window, cx);
        }
    }

    /// F: the tile with the keyboard, else the one under the pointer, else
    /// the one on the stage, else the only one.
    pub(super) fn on_full_screen_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let under = self.pointer.and_then(|p| match p.on {
            TileKey::Video(v) => Some(v),
            TileKey::Music(_) | TileKey::Person(_) => None,
        });
        let only = || {
            let mut all = self.surfaces.keys();
            all.next().copied().filter(|_| all.next().is_none())
        };
        let keyed = self.tiles.holder(window, cx).and_then(|on| {
            let of = |v: &VideoSource| ElementId::from(tile_id(TileKey::Video(*v))) == on;
            self.surfaces.keys().copied().find(of)
        });
        let on = self
            .full_screen()
            .or(keyed)
            .or(under)
            .or_else(|| self.grid(cx).stage())
            .or_else(only);
        if let Some(on) = on {
            self.toggle_full_screen(on, window, cx);
        }
    }

    /// The tile over the whole screen, on top of the app. The call card and
    /// the toasts are deferred too and come after it.
    pub(super) fn full_layer(
        &self,
        on: VideoSource,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let size = window.viewport_size();
        deferred(
            anchored().position(point(px(0.), px(0.))).child(
                div()
                    .debug_selector(|| "call-full-screen".into())
                    .occlude()
                    .w(size.width)
                    .h(size.height)
                    .bg(gpui::black())
                    .child(self.tile(TileKey::Video(on), false, cx))
                    .focus_trap("call-full-screen", &self.layer),
            ),
        )
    }
}
