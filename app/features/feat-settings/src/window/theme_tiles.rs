//! The theme tiles, three to a row: a strip of each theme's own colours over
//! its name (`drawThemeStrip` in J3vb/OwnCord (AGPL-3.0)
//! `Client/src/features/settings/appearanceDeckThemes.ts`).

use gpui::{
    BoxShadow, Context, Div, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, WindowAppearance, div,
    point, prelude::FluentBuilder as _, px,
};
use owncord_ui::kit::{IconName, icon};
use owncord_ui::theme::{OWN_THEME, ThemeTokens};
use owncord_ui::{Text, Theme, focus_ring};

use super::SettingsWindow;
use crate::narrow::tight;
use crate::pages::THEME_TILES;

/// A theme's deepest surface, sidebar, chat and accent, side by side.
fn strip(theme: ThemeTokens) -> Div {
    let c = theme.colors;
    let bands = [c.bg_tertiary, c.bg_secondary, c.bg_primary, c.accent];
    div()
        .h(px(22.))
        .flex()
        .overflow_hidden()
        .rounded(px(2.))
        .children(bands.map(|band| div().flex_1().h_full().bg(band)))
}

impl SettingsWindow {
    /// One tile per theme; the chosen one has a ring and a check mark.
    pub(crate) fn theme_tiles(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let t = *Theme::of(cx);
        let c = t.colors;
        let own = t.name == OWN_THEME;
        let chosen = self.theme_choice();
        let os_dark = !matches!(
            cx.window_appearance(),
            WindowAppearance::Light | WindowAppearance::VibrantLight
        );
        let tiles = (THEME_TILES.iter().zip(&self.theme_focus))
            .map(|(&(value, label), focus)| {
                let on = !own && chosen == value;
                let id = SharedString::from(format!("settings-theme-{value}"));
                let selector = id.to_string();
                let keyboard = focus.is_focused(window) && window.last_input_was_keyboard();
                let ring = BoxShadow {
                    color: c.header_primary,
                    offset: point(px(0.), px(0.)),
                    blur_radius: px(0.),
                    spread_radius: px(1.),
                    inset: true,
                };
                let name = div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .text_size(t.text.md)
                    .font_weight(FontWeight::SEMIBOLD)
                    .when(on, |d| {
                        let mark = icon(IconName::Check).size(px(14.));
                        d.text_color(c.header_primary).child(mark)
                    })
                    .child(div().min_w_0().truncate().child(Text::new(label).resolve()));
                div()
                    .id(id)
                    .debug_selector(move || selector.clone())
                    .min_w_0()
                    .p(px(8.))
                    .flex()
                    .flex_col()
                    .gap(px(7.))
                    .rounded(t.radius.sm)
                    .border_1()
                    .border_color(if on {
                        c.header_primary
                    } else {
                        c.border_control
                    })
                    .bg(c.bg_tertiary)
                    .text_color(c.text_normal)
                    .when(on, |d| d.shadow(vec![ring]))
                    .when(keyboard, |d| d.shadow(focus_ring(cx)))
                    .cursor_pointer()
                    .track_focus(focus)
                    .on_click(cx.listener(move |this, _, _, cx| this.pick_theme(value, cx)))
                    .on_key_down(
                        cx.listener(move |this, ev: &gpui::KeyDownEvent, window, cx| {
                            match ev.keystroke.key.as_str() {
                                "left" | "up" => this.step_theme(-1, window, cx),
                                "right" | "down" => this.step_theme(1, window, cx),
                                _ => return,
                            }
                            cx.stop_propagation();
                        }),
                    )
                    .child(strip(ThemeTokens::for_setting(value, os_dark)))
                    .child(name)
            })
            .collect::<Vec<_>>();
        div()
            .py(px(8.))
            .grid()
            .grid_cols(if tight(cx) { 2 } else { 3 })
            .gap(px(8.))
            .children(tiles)
    }
}
