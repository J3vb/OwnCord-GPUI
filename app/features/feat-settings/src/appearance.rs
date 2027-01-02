//! The Appearance page (UI-40): a sample chat that stays on top, then theme
//! and accent, text size and message density. Options and presets as the
//! current client's tab (J3vb/OwnCord
//! `Client/src/features/settings/AppearanceTab.ts`).

use gpui::{
    AnyElement, App, BoxShadow, Context, FocusHandle, InteractiveElement as _, IntoElement as _,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    point, prelude::FluentBuilder as _, px,
};
use owncord_client::settings::registry;
use owncord_ui::message_row::{MessageRowView, RowLook};
use owncord_ui::theme::OWN_THEME;
use owncord_ui::{Key, RichTextView, Text, Theme, UserText, parse_hex, time_text};
use owncord_viewmodel::{ViewModels, today};

use crate::narrow::{BESIDE_ROWS, narrow, tight};
use crate::pages::{Setting, section};
use crate::search::marked;
use crate::window::SettingsWindow;

const ACCENT: Setting = Setting::noted(
    registry::ACCENT,
    Key::AppearanceAccent,
    Key::AppearanceAccentDesc,
);
const FONT_SIZE: Setting = Setting::new(registry::FONT_SIZE, Key::AppearanceFontSize);
const ZOOM: Setting = Setting::noted(registry::ZOOM, Key::AppearanceZoom, Key::AppearanceZoomDesc);
const DENSITY: Setting = Setting::noted(
    registry::DENSITY,
    Key::AppearanceDensity,
    Key::AppearanceDensityDesc,
);
const CLOCK: Setting = Setting::noted(
    registry::TIME_FORMAT,
    Key::AppearanceClock,
    Key::AppearanceClockDesc,
);
const DATE: Setting = Setting::noted(
    registry::DATE_ORDER,
    Key::AppearanceDate,
    Key::AppearanceDateDesc,
);

/// The page's rows, for the search.
pub const SETTINGS: &[Setting] = &[
    Setting::new(registry::THEME, Key::SettingsTheme),
    ACCENT,
    FONT_SIZE,
    ZOOM,
    DENSITY,
    CLOCK,
    DATE,
];

/// The accent presets, in the current client's order.
pub const ACCENTS: [&str; 11] = [
    "#00c8ff", "#57f287", "#fee75c", "#eb459e", "#ed4245", "#f47b67", "#e78b38", "#ff7a45",
    "#3ba55d", "#5865f2", "#b9bbbe",
];

const DENSITIES: &[(&str, Key)] = &[
    ("cosy", Key::AppearanceCosy),
    ("compact", Key::AppearanceCompact),
    ("log", Key::AppearanceLog),
];

const CLOCKS: &[(&str, Key)] = &[
    ("auto", Key::AppearanceAuto),
    ("12h", Key::AppearanceClock12),
    ("24h", Key::AppearanceClock24),
];

const DATES: &[(&str, Key)] = &[
    ("auto", Key::AppearanceAuto),
    ("mdy", Key::AppearanceDateMdy),
    ("dmy", Key::AppearanceDateDmy),
    ("ymd", Key::AppearanceDateYmd),
];

/// The sample chat over the page: who, the name's role colour, how many days
/// ago and at which minute after six in the evening, the text and whether
/// the row starts a group. The first one is old enough to show a date.
const SAMPLE: [(&str, u32, i32, i8, Key, bool); 3] = [
    ("Mira", 0xe06c8a, 8, 2, Key::AppearanceSampleOne, true),
    ("Jonas", 0x2a9d8f, 0, 3, Key::AppearanceSampleTwo, true),
    ("Jonas", 0x2a9d8f, 0, 3, Key::AppearanceSampleThree, false),
];

/// What stays in sight over the page: the theme being edited, or the sample
/// chat.
pub(crate) fn pinned(
    view: &SettingsWindow,
    window: &Window,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    match view.own_themes.read(cx).editor().cloned() {
        Some(editor) => editor.update(cx, |e, cx| e.head(cx)),
        None => preview(view.models.read(cx), window, cx),
    }
}

/// Two people talking, drawn as the main chat draws them now.
fn preview(models: &ViewModels, window: &Window, cx: &App) -> AnyElement {
    let t = Theme::of(cx);
    let times = models.times.read(cx);
    let day = today(models.tz());
    // About what is left of the window beside the settings' own columns.
    let beside = if narrow(cx) { BESIDE_ROWS } else { 520. };
    let width = window.viewport_size().width - px(beside);
    let look =
        RowLook::default().settle(t.density(window.viewport_size()), true, width.max(px(1.)));
    let rows = SAMPLE
        .iter()
        .map(|&(name, color, days, minute, text, head)| {
            let time = if head && look == RowLook::Cosy {
                time_text(times.sample(days, 18, minute, day))
            } else {
                times.clock(day.at(18, minute, 0, 0)).into()
            };
            let body = RichTextView::sample(
                SharedString::from(format!("appearance-sample-{text:?}")),
                &Text::new(text).resolve(),
            );
            MessageRowView::new(UserText::new(name), body, time, head)
                .author_color(Theme::name_color(Some(gpui::rgb(color).into()), cx))
                .look(look)
        });
    let chat = div()
        .debug_selector(|| "settings-appearance-preview".into())
        .my(px(8.))
        .pb(px(8.))
        .rounded(t.radius.sm)
        .border_1()
        .border_color(t.colors.border)
        .bg(t.colors.bg_primary)
        .overflow_hidden()
        .children(rows)
        .into_any_element();
    section(Key::AppearancePreview, [chat], cx)
}

pub(crate) fn page(
    view: &SettingsWindow,
    window: &Window,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    if let Some(editor) = view.own_themes.read(cx).editor().cloned() {
        return editor.update(cx, |e, cx| e.sections(window, cx));
    }
    let tiles = view.theme_tiles(window, cx).into_any_element();
    let accent = accent_row(view, window, cx);
    // What is drawn: Large font can raise it over the slider.
    let drawn = Some(Theme::of(cx).adjust.text_px);
    let size = view.slider(FONT_SIZE.key, Key::SettingPixels, drawn, cx);
    let size = FONT_SIZE.row(size, cx);
    let zoom = ZOOM.row(view.zoom_control(cx), cx);
    let phone = Theme::of(cx).layout.phone(window.viewport_size());
    // Log is the last, and a phone has none.
    let densities = match DENSITIES.split_last() {
        Some((_, rest)) if phone => rest,
        _ => DENSITIES,
    };
    let density = view.choice(DENSITY.key, densities, window, cx);
    let density = DENSITY.row(density, cx);
    let clock = view.choice(CLOCK.key, CLOCKS, window, cx);
    let clock = CLOCK.row(clock, cx);
    let date = view.choice(DATE.key, DATES, window, cx);
    let date = DATE.row(date, cx);
    let own = view.own_themes.update(cx, |own, cx| own.section(cx));
    let mut page = vec![
        section(Key::SettingsTheme, [tiles], cx),
        section(Key::AppearanceAccent, [accent], cx),
        section(Key::AppearanceTextSize, [size, zoom, density], cx),
        section(Key::AppearanceTime, [clock, date], cx),
    ];
    page.extend(own);
    page
}

/// The choices of the accent row: the theme's own (empty), then the
/// presets.
fn accents() -> impl Iterator<Item = &'static str> {
    std::iter::once("").chain(ACCENTS)
}

/// How many swatches the accent row has.
pub(crate) const ACCENT_CHOICES: usize = ACCENTS.len() + 1;

fn accent_row(
    view: &SettingsWindow,
    window: &Window,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    let t = *Theme::of(cx);
    let c = t.colors;
    let chosen = view.text_setting(registry::ACCENT);
    let at = accents().position(|a| a == chosen);
    let own = t.own_accent;
    let note = if t.name == OWN_THEME {
        Some(Key::ThemeOwnAccent)
    } else {
        ACCENT.note
    };
    let swatches = accents()
        .zip(&view.accent_focus)
        .enumerate()
        .map(|(i, (value, focus))| {
            let on = at == Some(i);
            let name = if value.is_empty() {
                "theme"
            } else {
                value.trim_start_matches('#')
            };
            let label = if value.is_empty() {
                Text::new(Key::AppearanceAccentTheme).resolve()
            } else {
                value.into()
            };
            swatch(name, parse_hex(value).unwrap_or(own), on, focus, window, cx)
                .tooltip(owncord_ui::kit::tooltip(label))
                .on_click(
                    cx.listener(move |this, _, window, cx| this.pick_accent(value, window, cx)),
                )
                .on_key_down(
                    cx.listener(move |this, ev: &gpui::KeyDownEvent, window, cx| {
                        match ev.keystroke.key.as_str() {
                            "left" | "up" => this.step_accent(i, ACCENT_CHOICES - 1, window, cx),
                            "right" | "down" => this.step_accent(i, 1, window, cx),
                            _ => return,
                        }
                        cx.stop_propagation();
                    }),
                )
        })
        .collect::<Vec<_>>();
    let control = div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(5.))
        .children(swatches)
        .child(
            div()
                .when(!tight(cx), |d| d.ml(px(7.)))
                .child(view.accent_field.render("settings-accent-hex", window, cx)),
        );
    div()
        .py(px(12.))
        .flex()
        .flex_col()
        .gap(px(8.))
        .child(control)
        .child(
            div()
                .text_size(t.text.xs)
                .text_color(c.text_muted)
                .children(note.map(|k| marked(Text::new(k).resolve(), cx))),
        )
        .into_any_element()
}

fn swatch(
    name: &str,
    color: gpui::Hsla,
    on: bool,
    focus: &FocusHandle,
    window: &Window,
    cx: &App,
) -> gpui::Stateful<gpui::Div> {
    let c = Theme::of(cx).colors;
    let id = SharedString::from(format!("settings-accent-{name}"));
    let sel = id.to_string();
    let keyboard = focus.is_focused(window) && window.last_input_was_keyboard();
    // A gap in the card's colour, then the ring.
    let ring = |color, spread| BoxShadow {
        color,
        offset: point(px(0.), px(0.)),
        blur_radius: px(0.),
        spread_radius: px(spread),
        inset: false,
    };
    let around = if keyboard {
        Some(c.focus_ring)
    } else {
        on.then_some(c.header_primary)
    };
    div()
        .id(id)
        .debug_selector(move || sel.clone())
        .track_focus(focus)
        .size(px(24.))
        .rounded(Theme::of(cx).radius.sm)
        .bg(color)
        .when_some(around, |d, around| {
            d.shadow(vec![ring(around, 4.), ring(c.bg_secondary, 2.)])
        })
        .cursor_pointer()
}

impl SettingsWindow {
    /// Picks the accent `value` (`#rrggbb`, empty for the theme's own) and
    /// shows it in the hex field.
    pub fn pick_accent(&mut self, value: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.set_text(registry::ACCENT, value, cx);
        self.accent_field.set_value(value, window, cx);
    }

    /// Picks the swatch `step` places after `from` and moves the focus to
    /// it (arrow keys, as in a radio group).
    fn step_accent(
        &mut self,
        from: usize,
        step: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let next = (from + step) % ACCENT_CHOICES;
        if let Some(value) = accents().nth(next) {
            self.pick_accent(value, window, cx);
        }
        if let Some(focus) = self.accent_focus.get(next) {
            window.focus(focus, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_preset_and_density_is_a_valid_setting() {
        let check = |key: &str, v: &str| {
            let value = owncord_client::SettingValue::Text(v.into());
            registry::find(key).unwrap().check(value).is_some()
        };
        assert!(accents().all(|a| check(registry::ACCENT, a)));
        assert!(DENSITIES.iter().all(|(d, _)| check(registry::DENSITY, d)));
    }
}
