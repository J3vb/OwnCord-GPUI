//! What a menu can start with and hold besides its entries: a bar that says
//! what it is for, a small heading over a group, and a row of buttons that
//! each do their thing with one press (UI-175). The sizes are those of
//! J3vb/OwnCord (AGPL-3.0): `Client/src/styles/app/deck-menus.css`.
//!
//! For the arrows the row is one entry: up and down pass it, left and right
//! go through its buttons, Enter presses one.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    App, Context, Hsla, InteractiveElement as _, IntoElement, MouseButton, ParentElement as _,
    RenderOnce, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};

use super::menu_entries::ICON_ROOM;
use crate::components::{emoji_or_text, eyebrow};
use crate::kit::{MenuHandler, tooltip};
use crate::text::Text;
use crate::theme::Theme;
use crate::{EmojiPicture, focus_ring};

/// The kit's padding round the entries and inside each, and the room it keeps
/// for their icons.
const EDGE: f32 = 4.;
const INNER: f32 = 8.;
/// The width of a menu with a head at least.
const WIDTH: f32 = 264.;
const HEAD_HEIGHT: f32 = 30.;
/// The most the name in the head takes before it is cut.
const HEAD_NAME: f32 = 220.;
const TILE_HEIGHT: f32 = 30.;
const TILE_EMOJI: f32 = 18.;

/// One button of the row.
#[derive(Clone)]
pub struct MenuTile {
    emoji: SharedString,
    picture: Option<EmojiPicture>,
    label: SharedString,
    on: bool,
    press: MenuHandler,
}

impl MenuTile {
    /// A button that shows `emoji` (`picture` when it has one), named `label`
    /// in its tooltip.
    pub fn new(
        emoji: SharedString,
        picture: Option<EmojiPicture>,
        label: Text,
        press: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            emoji,
            picture,
            label: label.resolve(),
            on: false,
            press: Rc::new(press),
        }
    }

    /// Whether it is chosen already: a press takes that back.
    #[must_use]
    pub fn on(mut self, on: bool) -> Self {
        self.on = on;
        self
    }
}

/// The colour the kit writes the entry with the highlight in. The kit does
/// not tell an entry that it has it, so this differs from `ink` by less than
/// can be seen, and [`Tiles`] looks for it.
pub(crate) fn highlight_ink(ink: Hsla) -> Hsla {
    let by = if ink.l > 0.5 { -0.001 } else { 0.001 };
    Hsla {
        l: ink.l + by,
        ..ink
    }
}

/// How far an entry's content goes to the left to reach its edge.
fn to_edge(icons: bool) -> f32 {
    INNER + if icons { ICON_ROOM } else { 0. }
}

/// The bar across the top of a menu: the `kind` of thing it is for at the
/// left and which one at the right, `icons` as the kit's.
pub(crate) fn head(kind: SharedString, name: SharedString, icons: bool) -> PopupMenuItem {
    let line = move |_: &mut Window, cx: &mut App| {
        let t = Theme::of(cx);
        let c = t.colors;
        div()
            .debug_selector(|| "menu-head".into())
            .flex_1()
            .min_w(px(WIDTH))
            .h(px(HEAD_HEIGHT))
            .mt(px(-EDGE))
            .mb(px(EDGE))
            .ml(px(-EDGE - to_edge(icons)))
            .mr(px(-EDGE - INNER))
            .px(px(10.))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.))
            .rounded_t(cx.theme().radius)
            .bg(c.bg_tertiary)
            .border_b_1()
            .border_color(c.border)
            .child(eyebrow(&kind, t))
            .child(
                div()
                    .min_w_0()
                    .max_w(px(HEAD_NAME))
                    .truncate()
                    .text_size(t.text.xs)
                    .text_color(c.text_muted)
                    .child(name.clone()),
            )
    };
    PopupMenuItem::element(line).disabled(true)
}

/// A small heading over a group of entries.
pub(crate) fn heading(label: SharedString, icons: bool) -> PopupMenuItem {
    let line = move |_: &mut Window, cx: &mut App| {
        eyebrow(&label, Theme::of(cx))
            .flex_1()
            .pt(px(6.))
            .pb(px(2.))
            .ml(px(if icons { -ICON_ROOM } else { 0. }))
    };
    PopupMenuItem::element(line).disabled(true)
}

/// Where the keyboard is in the row.
#[derive(Default)]
struct At {
    tile: Cell<usize>,
    /// The row has the highlight of the menu.
    lit: Cell<bool>,
}

/// The row of `tiles` as an entry of the menu that `cx` builds.
pub(crate) fn row(
    tiles: &Rc<[MenuTile]>,
    icons: bool,
    window: &Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenuItem {
    let at = Rc::<At>::default();
    row_keys(&at, tiles.len().saturating_sub(1), window, cx);
    let (drawn, pressed, place) = (Rc::clone(tiles), Rc::clone(tiles), Rc::clone(&at));
    PopupMenuItem::element(move |_, _| Tiles {
        tiles: Rc::clone(&drawn),
        at: Rc::clone(&place),
        icons,
    })
    .on_click(move |_, window, cx| {
        if let Some(tile) = pressed.get(at.tile.get()) {
            (tile.press)(window, cx);
        }
    })
}

/// Left and right go through the row while it has the highlight.
fn row_keys(at: &Rc<At>, last: usize, window: &Window, cx: &mut Context<PopupMenu>) {
    use gpui::Focusable as _;
    let (menu, opened_in, at) = (
        cx.entity().downgrade(),
        window.window_handle(),
        Rc::clone(at),
    );
    let keys = cx.intercept_keystrokes(move |ev, window, cx| {
        if !at.lit.get() || ev.keystroke.modifiers.modified() || window.window_handle() != opened_in
        {
            return;
        }
        let Some(menu) = menu
            .upgrade()
            .filter(|m| m.focus_handle(cx).contains_focused(window, cx))
        else {
            return;
        };
        let here = at.tile.get();
        at.tile.set(match ev.keystroke.key.as_str() {
            "left" => here.saturating_sub(1),
            "right" => (here + 1).min(last),
            _ => return,
        });
        cx.stop_propagation();
        menu.update(cx, |_, cx| cx.notify());
    });
    cx.on_release(move |_, _| drop(keys)).detach();
}

#[derive(IntoElement)]
struct Tiles {
    tiles: Rc<[MenuTile]>,
    at: Rc<At>,
    icons: bool,
}

impl RenderOnce for Tiles {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let lit = window.text_style().color == cx.theme().accent_foreground;
        self.at.lit.set(lit);
        let ring = (lit && window.last_input_was_keyboard()).then(|| focus_ring(cx));
        let here = self.at.tile.get();
        div()
            .debug_selector(|| "menu-tiles".into())
            .flex_1()
            .h(px(TILE_HEIGHT))
            // Over the whole entry: the highlight is on one button, not on all.
            .my(px(-EDGE))
            .ml(px(-to_edge(self.icons)))
            .mr(px(-INNER))
            .bg(cx.theme().popover)
            .flex()
            .children(self.tiles.iter().enumerate().map(|(n, tile)| {
                let (entered, pressed) = (Rc::clone(&self.at), Rc::clone(&self.at));
                div()
                    .id(("menu-tile", n))
                    .debug_selector(move || format!("menu-tile-{n}"))
                    .flex_1()
                    .h_full()
                    .py(px(1.))
                    // Half of the gap on each side: a press between two
                    // buttons is one of them.
                    .when(n > 0, |d| d.pl(px(3.)))
                    .when(n + 1 < self.tiles.len(), |d| d.pr(px(3.)))
                    .cursor_pointer()
                    .tooltip(tooltip(tile.label.clone()))
                    .on_mouse_move(move |_, _, _| entered.tile.set(n))
                    // The entry is what is clicked; this says which button.
                    .on_mouse_down(MouseButton::Left, move |_, _, _| pressed.tile.set(n))
                    .child(
                        div()
                            .relative()
                            .size_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(t.radius.sm)
                            .bg(if tile.on { c.bg_active } else { c.bg_tertiary })
                            .border_1()
                            .border_color(if tile.on { c.accent } else { c.border_control })
                            // Colour is not the only sign of one that is given.
                            .when(tile.on, |d| {
                                d.child(
                                    div()
                                        .absolute()
                                        .top_0()
                                        .right(px(3.))
                                        .text_size(t.text.xxs)
                                        .text_color(c.accent_text)
                                        .child("\u{2713}"),
                                )
                            })
                            .hover(move |s| s.bg(c.bg_hover))
                            .when_some(ring.clone().filter(|_| n == here), |d, ring| d.shadow(ring))
                            .text_size(px(TILE_EMOJI))
                            .child(emoji_or_text(
                                tile.picture.clone(),
                                tile.emoji.clone(),
                                px(TILE_EMOJI),
                            )),
                    )
            }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ThemeTokens;

    /// Otherwise the row would think that it has the highlight at all times.
    #[test]
    fn the_highlight_is_told_from_the_other_entries_in_every_theme() {
        for name in ["dark", "neon-glow", "midnight", "gunmetal", "light"] {
            let ink = ThemeTokens::by_name(name).unwrap().colors.text_normal;
            assert_ne!(highlight_ink(ink), ink, "{name}");
        }
        for ink in [gpui::white(), gpui::black()] {
            assert_ne!(highlight_ink(ink), ink);
        }
    }
}
