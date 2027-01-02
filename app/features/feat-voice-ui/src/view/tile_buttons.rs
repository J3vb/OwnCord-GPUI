//! The buttons over the picture of a tile: what to do with it at the top
//! right, its size and its pin at the top left.

use gpui::{
    AnyElement, Context, Hsla, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px,
};
use owncord_client::types::VideoSource;
use owncord_ui::kit::{IconName, icon};
use owncord_ui::{Button, Key, MenuSide, Text, Theme};
use owncord_viewmodel::{TileKey, TileSize};

use super::call_view::CallView;
use super::plate::{dark, shown_name};
use super::tile::{Room, Seat};
use super::tile_menu::menu_of;

/// How wide and high a button is, and the one with "...".
const SIDE: f32 = 32.;
const MORE: f32 = 24.;
/// The icon in it.
const GLYPH: f32 = 16.;

/// What a button of a tile does.
type Run = Box<dyn Fn(&mut CallView, &mut Window, &mut Context<CallView>)>;

/// A tile of growing size, as J3vb/OwnCord (AGPL-3.0)
/// `Client/src/lib/icons.ts` draws it. A border does not take the colour of
/// the text, so it needs one: `ink`.
fn size_face(size: TileSize, ink: Hsla) -> gpui::Div {
    let (w, h) = match size {
        TileSize::Small => (8.6, 6.6),
        TileSize::Medium => (11.3, 8.6),
        TileSize::Large => (14.6, 11.3),
    };
    div()
        .w(px(w))
        .h(px(h))
        .rounded(px(1.))
        .border(px(1.3))
        .border_color(ink)
}

impl CallView {
    /// The buttons at the top right: stop, back to the grid, a window of its
    /// own, full screen and more.
    pub(super) fn tile_buttons(
        &self,
        source: VideoSource,
        room: Room,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let grid = self.grid(cx);
        let (own, plays) = (grid.own(source), grid.plays(source));
        let (popped, staged) = (grid.popped(source), grid.stage() == Some(source));
        let (full, narrow) = (room.seat == Seat::Full, room.narrow());
        let mut buttons: Vec<AnyElement> = Vec::new();
        if plays && !own && !narrow {
            let run: Run = Box::new(move |v, window, cx| {
                v.keys_to_tile(source, window, cx);
                v.play(source, false, cx);
            });
            let (glyph, label) = (IconName::EyeOff, Key::CallStopWatching);
            buttons.push(self.tile_button("stop", glyph, label, cx, run));
        }
        if staged && !full && !narrow {
            let run: Run = Box::new(|v, _, cx| v.with_grid(cx, |g| g.set_stage(None)));
            let (glyph, label) = (IconName::LayoutGrid, Key::CallBackToGrid);
            buttons.push(self.tile_button("grid", glyph, label, cx, run));
        }
        if !popped && !narrow {
            buttons.push(self.pop_button(source, room.seat, cx));
        }
        if plays && !popped && !narrow {
            let (glyph, label) = if full {
                (IconName::Minimize, Key::CallMenuExitFullScreen)
            } else {
                (IconName::Maximize, Key::CallMenuFullScreen)
            };
            let run: Run = Box::new(move |v, window, cx| v.toggle_full_screen(source, window, cx));
            buttons.push(self.tile_button("full", glyph, label, cx, run));
        }
        if !full {
            buttons.push(self.more_button(source, cx));
        }
        self.button_row("tile-buttons", TileKey::Video(source), buttons, cx)
    }

    /// Pop out, with its word on the stage.
    fn pop_button(&self, source: VideoSource, seat: Seat, cx: &mut Context<Self>) -> AnyElement {
        let run: Run = Box::new(move |v, window, cx| {
            v.keys_to_tile(source, window, cx);
            v.pop_out(source, true, cx);
        });
        let glyph = IconName::PictureInPicture2;
        if seat != Seat::Stage {
            return self.tile_button("pop-out", glyph, Key::CallPopOut, cx, run);
        }
        let word = div()
            .px(px(8.))
            .flex()
            .items_center()
            .gap(px(5.))
            .text_size(Theme::of(cx).text.xs)
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .child(icon(glyph).size(px(GLYPH)))
            .child(Text::new(Key::CallPopOut).resolve());
        self.scrim_button("pop-out", Key::CallPopOut, word, false, cx, run)
    }

    /// "...", which opens the menu of the tile.
    fn more_button(&self, source: VideoSource, cx: &mut Context<Self>) -> AnyElement {
        let key = TileKey::Video(source);
        let name = shown_name(self.grid(cx).person(source.user));
        let label = Text::new(Key::CallTileMore).arg("name", name);
        let (items, opened) = (cx.entity().downgrade(), cx.entity().downgrade());
        let face = icon(IconName::Ellipsis).size(px(GLYPH));
        dark(cx)
            .debug_selector(|| "tile-more".into())
            .child(
                Button::on_scrim("tile-more", label, face, MORE, cx).with_menu_at(
                    MenuSide::BelowEnd,
                    move |cx| menu_of(&items, source, cx),
                    move |open, _, cx| {
                        opened.update(cx, |v, cx| v.menu_open(key, open, cx)).ok();
                    },
                ),
            )
            .into_any_element()
    }

    /// Small, Medium, Large and Pin, at the top left.
    pub(super) fn arrange_buttons(
        &self,
        source: VideoSource,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = Theme::of(cx).colors;
        let grid = self.grid(cx);
        let (now, pinned) = (grid.size(source), grid.pinned(source));
        let sizes = [
            ("small", TileSize::Small, Key::CallSmall),
            ("medium", TileSize::Medium, Key::CallMedium),
            ("large", TileSize::Large, Key::CallLarge),
        ];
        let sizes = sizes.map(|(id, size, label)| {
            let run: Run = Box::new(move |v, _, cx| v.with_grid(cx, |g| g.set_size(source, size)));
            let ink = if now == size {
                c.on_accent
            } else {
                gpui::white()
            };
            self.scrim_button(id, label, size_face(size, ink), now == size, cx, run)
        });
        let sizes = div().flex().gap(px(2.)).children(sizes);
        let run: Run = Box::new(move |v, _, cx| v.with_grid(cx, |g| g.toggle_pin(source)));
        let label = if pinned { Key::CallUnpin } else { Key::CallPin };
        let face = icon(IconName::Pin).size(px(GLYPH));
        let pin = self.scrim_button("pin", label, face, pinned, cx, run);
        let both = vec![sizes.into_any_element(), pin];
        self.button_row("tile-arrange", TileKey::Video(source), both, cx)
    }

    /// The row some buttons of the tile `key` are in.
    fn button_row(
        &self,
        name: &'static str,
        key: TileKey,
        buttons: Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .debug_selector(move || name.into())
            // A press on a button is not one on the tile.
            .id(name)
            .on_mouse_move(cx.listener(move |this, _, _, cx| this.pointer_moved(key, cx)))
            .on_click(|_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .flex_none()
            .flex()
            .items_center()
            .gap(px(4.))
            .children(buttons)
            .into_any_element()
    }

    fn tile_button(
        &self,
        id: &'static str,
        glyph: IconName,
        label: Key,
        cx: &mut Context<Self>,
        run: Run,
    ) -> AnyElement {
        let face = icon(glyph).size(px(GLYPH));
        self.scrim_button(id, label, face, false, cx, run)
    }

    fn scrim_button(
        &self,
        id: &'static str,
        label: Key,
        face: impl IntoElement,
        on: bool,
        cx: &mut Context<Self>,
        run: Run,
    ) -> AnyElement {
        let c = Theme::of(cx).colors;
        let me = cx.entity().downgrade();
        let face = div().when(on, |d| d.text_color(c.on_accent)).child(face);
        dark(cx)
            .debug_selector(move || format!("tile-{id}"))
            .when(on, |d| d.bg(c.accent))
            .child(
                Button::on_scrim(id, Text::new(label), face, SIDE, cx).on_click(
                    move |window, cx| {
                        me.update(cx, |v, cx| run(v, window, cx)).ok();
                    },
                ),
            )
            .into_any_element()
    }
}
