//! The settings window (UI-15): a window over the app with a dimmed
//! backdrop. A 42 px title bar (breadcrumb, search, Esc chip, close), a
//! 224 px nav (who is signed in, USER SETTINGS, APP SETTINGS, Log out,
//! version) and the page. Sizes as the current client's Deck settings
//! (`Client/src/styles/app/deck-settings.css` in J3vb/OwnCord): at most
//! 1280 x 960, inset by `clamp(24, 9vw, 120)` and `clamp(24, 6.4vh, 60)`;
//! below 900 px wide or 600 px tall it fills the app.

use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, AppContext as _, Context, Entity, FocusHandle, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, Pixels, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, Subscription, Window, div, prelude::FluentBuilder as _, px,
};
use owncord_client::SettingValue;
use owncord_client::settings::registry;
use owncord_client::types::{DeviceInfo, DeviceKind, SessionId};
use owncord_ui::components::Avatar;
use owncord_ui::kit::icon;
use owncord_ui::{
    Button, ButtonKind, ConfirmDialog, FieldEvent, Key, MenuItem, OverlayHost, Text, TextField,
    Theme, ThemeTokens, UserText,
};
use owncord_viewmodel::{SettingsGroup, SettingsTab, ViewModels};

use crate::SettingsActions;
use crate::actions::{CloseSettings, FocusNext, FocusPrev, SETTINGS_CONTEXT};
use crate::pages::{self, BUILT, row, section, tab_label};

/// The window's size inside an app area of `w` x `h`: the Deck rule.
#[must_use]
pub fn window_size(w: f32, h: f32) -> (f32, f32) {
    if w < 900. || h < 600. {
        return (w, h);
    }
    let inset_x = (w * 0.09).clamp(24., 120.);
    let inset_y = (h * 0.064).clamp(24., 60.);
    ((w - 2. * inset_x).min(1280.), (h - 2. * inset_y).min(960.))
}

/// The settings window.
pub struct SettingsWindow {
    models: Entity<ViewModels>,
    actions: Rc<dyn SettingsActions>,
    search: TextField,
    focus: FocusHandle,
    overlay: Entity<OverlayHost>,
    devices: Vec<DeviceInfo>,
    /// Whether the device list was read since the window opened.
    devices_read: bool,
    /// What had the focus before the window opened; it gets it back.
    back: Option<FocusHandle>,
    /// One focus stop per nav tab, in `SettingsTab::ALL` order.
    tab_focus: Vec<FocusHandle>,
    /// One focus stop per theme tile, in `pages::THEME_TILES` order.
    theme_focus: Vec<FocusHandle>,
    /// Whether the window was open at the last navigator change.
    was_open: bool,
    _subscriptions: Vec<Subscription>,
}

impl SettingsWindow {
    /// The window over `models`, changing settings through `actions`.
    pub fn new(
        models: Entity<ViewModels>,
        actions: Rc<dyn SettingsActions>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search = TextField::new(Text::new(Key::SettingsSearch), false, window, cx);
        let navigator = models.read(cx).navigator.clone();
        let subs = vec![
            search.subscribe(window, cx, |_, _: FieldEvent, _, cx| cx.notify()),
            cx.observe_in(&navigator, window, |this, navigator, window, cx| {
                let open = navigator.read(cx).settings().is_some();
                if open && !this.was_open {
                    this.opened(window, cx);
                } else if !open && this.was_open {
                    this.closed(window, cx);
                }
                this.was_open = open;
                cx.notify();
            }),
        ];
        let mut this = Self {
            models,
            actions,
            search,
            focus: cx.focus_handle(),
            overlay: cx.new(OverlayHost::new),
            devices: Vec::new(),
            devices_read: false,
            tab_focus: SettingsTab::ALL
                .iter()
                .map(|_| cx.focus_handle().tab_stop(true))
                .collect(),
            theme_focus: pages::THEME_TILES
                .iter()
                .map(|_| cx.focus_handle().tab_stop(true))
                .collect(),
            back: None,
            was_open: false,
            _subscriptions: subs,
        };
        if navigator.read(cx).settings().is_some() {
            this.was_open = true;
            this.opened(window, cx);
        }
        this
    }

    /// Each time the window opens: keys go to it and the device list is
    /// read again (a headset may have been plugged in).
    fn opened(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.back = window.focused(cx);
        self.overlay.update(cx, |o, cx| o.clear(cx));
        window.focus(&self.focus, cx);
        self.search.set_value("", window, cx);
        self.reload_devices(cx);
    }

    /// However it closed (Escape, the X, leaving for the sign-in screen):
    /// a dialog it showed goes too, and the focus goes back.
    fn closed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.overlay.update(cx, |o, cx| o.clear(cx));
        if let Some(back) = self.back.take() {
            window.focus(&back, cx);
        }
    }

    fn reload_devices(&mut self, cx: &mut Context<Self>) {
        self.devices_read = false;
        let task = self.actions.audio_devices(cx);
        cx.spawn(async move |this, cx| {
            let devices = task.await;
            this.update(cx, |this, cx| {
                this.devices = devices;
                this.devices_read = true;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// The open tab.
    #[must_use]
    pub fn tab(&self, cx: &gpui::App) -> Option<SettingsTab> {
        self.models.read(cx).navigator.read(cx).settings()
    }

    /// Shows `tab`.
    pub fn show(&mut self, tab: SettingsTab, cx: &mut Context<Self>) {
        let navigator = self.models.read(cx).navigator.clone();
        navigator.update(cx, |n, cx| {
            if n.open_settings(tab) {
                cx.notify();
            }
        });
    }

    /// Closes the window (Escape, the X).
    pub fn close(&mut self, cx: &mut Context<Self>) {
        let navigator = self.models.read(cx).navigator.clone();
        navigator.update(cx, |n, cx| {
            if n.close_settings() {
                cx.notify();
            }
        });
    }

    /// The built tabs the search keeps, in nav order.
    #[must_use]
    pub fn visible_tabs(&self, cx: &gpui::App) -> Vec<SettingsTab> {
        let q = self.search.value(cx);
        BUILT
            .iter()
            .copied()
            .filter(|t| pages::matches(*t, &q))
            .collect()
    }

    /// Picks the device `id` (empty: the OS default) for `kind`.
    pub fn pick_device(&mut self, kind: DeviceKind, id: &str, cx: &mut Context<Self>) {
        let key = match kind {
            DeviceKind::AudioInput => registry::INPUT_DEVICE,
            DeviceKind::AudioOutput => registry::OUTPUT_DEVICE,
            DeviceKind::Camera => registry::CAMERA_DEVICE,
        };
        // A device id is at most 512 bytes; the OS gives shorter ones, so
        // a refusal here only drops a pick nobody can make.
        self.actions
            .store()
            .set(key, SettingValue::Text(Arc::from(id)))
            .ok();
        cx.notify();
    }

    /// The label of the device picked for `kind`.
    #[must_use]
    pub fn device_label(&self, kind: DeviceKind, cx: &gpui::App) -> SharedString {
        let _ = cx;
        let key = match kind {
            DeviceKind::AudioInput => registry::INPUT_DEVICE,
            DeviceKind::AudioOutput => registry::OUTPUT_DEVICE,
            DeviceKind::Camera => registry::CAMERA_DEVICE,
        };
        let id = self
            .actions
            .store()
            .get(key)
            .and_then(|v| v.as_text().map(str::to_owned))
            .unwrap_or_default();
        if id.is_empty() {
            return Text::new(Key::SettingsDeviceDefault).resolve();
        }
        match self
            .devices
            .iter()
            .find(|d| d.kind == kind && *d.id.0 == id)
        {
            Some(d) => SharedString::from(d.name.to_string()),
            // Until the list is read, the pick shows as it is saved.
            None if !self.devices_read => SharedString::from(id),
            None => Text::new(Key::SettingsDeviceMissing)
                .arg("name", id)
                .resolve(),
        }
    }

    /// The active server's live session and name.
    fn active_session(&self, cx: &gpui::App) -> Option<(SessionId, String)> {
        let m = self.models.read(cx);
        let servers = m.servers.read(cx);
        let e = servers.active()?;
        Some((e.session?, e.name.to_string()))
    }

    fn confirm_log_out(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((session, server)) = self.active_session(cx) else {
            return;
        };
        let me = cx.entity().downgrade();
        ConfirmDialog::ask(
            &self.overlay,
            "settings-log-out",
            Text::new(Key::LogOut),
            vec![
                Text::new(Key::LogOutBody).arg("server", server),
                Text::new(Key::LogOutForgets),
            ],
            Text::new(Key::LogOut),
            ButtonKind::Danger,
            move |_, cx| {
                me.update(cx, |s, cx| {
                    // The session may have ended while the dialog was open.
                    if s.active_session(cx).map(|(id, _)| id) == Some(session) {
                        s.actions.log_out(session, cx);
                    }
                })
                .ok();
            },
            window,
            cx,
        );
    }

    fn title_bar(&self, tab: SettingsTab, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = *Theme::of(cx);
        let c = t.colors;
        let group = match tab.group() {
            SettingsGroup::User => Key::SettingsCrumbUser,
            SettingsGroup::App => Key::SettingsCrumbApp,
        };
        div()
            .h(px(42.))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(10.))
            .px(px(14.))
            .border_b_1()
            .border_color(c.border)
            .bg(c.bg_secondary)
            .child(
                div()
                    .text_size(t.text.xs)
                    .font_weight(FontWeight::BOLD)
                    .text_color(c.header_primary)
                    .child(Text::new(Key::Settings).resolve().to_uppercase()),
            )
            .child(div().text_color(c.text_muted).child("/"))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(t.text.sm)
                    .text_color(c.text_muted)
                    .child(format!("{} · ", Text::new(group).resolve()))
                    .child(
                        div()
                            .flex_none()
                            .text_color(c.header_primary)
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(Text::new(tab_label(tab)).resolve()),
                    )
                    .flex()
                    .items_center(),
            )
            .child(
                div()
                    .debug_selector(|| "settings-search".into())
                    .w(px(240.))
                    .h(px(28.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .px(px(8.))
                    .rounded(t.radius.sm)
                    .border_1()
                    .border_color(c.border)
                    .bg(c.bg_tertiary)
                    .child(icon(owncord_ui::kit::IconName::Search).size(px(14.)))
                    .child(
                        div()
                            .flex_1()
                            .child(self.search.render_plain("settings-search-field".into())),
                    ),
            )
            .child(
                div()
                    .px(px(6.))
                    .py(px(1.))
                    .rounded(t.radius.sm)
                    .border_1()
                    .border_color(c.border)
                    .bg(c.bg_tertiary)
                    .text_size(t.text.xxs)
                    .text_color(c.text_muted)
                    .child("ESC"),
            )
            .child(
                div().debug_selector(|| "settings-close".into()).child(
                    Button::icon(
                        "settings-close",
                        owncord_ui::kit::IconName::X,
                        Text::new(Key::SettingsClose),
                    )
                    .on_click({
                        let me = cx.entity().downgrade();
                        move |_, cx| {
                            me.update(cx, |s, cx| s.close(cx)).ok();
                        }
                    }),
                ),
            )
    }

    fn nav(
        &self,
        active: SettingsTab,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let t = *Theme::of(cx);
        let c = t.colors;
        let tabs = self.visible_tabs(cx);
        let m = self.models.read(cx);
        let name = m
            .servers
            .read(cx)
            .active()
            .and_then(|e| e.user_name.clone())
            .map(|n| SharedString::from(n.to_string()))
            .unwrap_or_default();
        let signed_in = m
            .servers
            .read(cx)
            .active()
            .is_some_and(|e| e.session.is_some());
        let heading = |key: Key| {
            div()
                .px(px(8.))
                .pt(px(10.))
                .pb(px(5.))
                .text_size(t.text.xxs)
                .font_weight(FontWeight::BOLD)
                .text_color(c.text_muted)
                .child(Text::new(key).resolve().to_uppercase())
        };
        let mut items: Vec<AnyElement> = Vec::new();
        for (group, key) in [
            (SettingsGroup::User, Key::SettingsUserHeading),
            (SettingsGroup::App, Key::SettingsAppHeading),
        ] {
            let in_group: Vec<SettingsTab> = tabs
                .iter()
                .copied()
                .filter(|x| x.group() == group)
                .collect();
            if in_group.is_empty() {
                continue;
            }
            items.push(heading(key).into_any_element());
            for tab in in_group {
                let on = tab == active;
                let id = SharedString::from(format!("settings-tab-{}", tab.id()));
                let sel = id.to_string();
                let focus = SettingsTab::ALL
                    .iter()
                    .position(|x| *x == tab)
                    .and_then(|i| self.tab_focus.get(i).cloned());
                items.push(
                    div()
                        .id(id)
                        .debug_selector(move || sel.clone())
                        .when_some(focus, |d, f| {
                            d.track_focus(&f)
                                .when(f.is_focused(window), |d| d.bg(c.bg_hover))
                        })
                        .on_key_down(cx.listener(move |this, ev: &gpui::KeyDownEvent, _, cx| {
                            if matches!(ev.keystroke.key.as_str(), "enter" | "space") {
                                this.show(tab, cx);
                                cx.stop_propagation();
                            }
                        }))
                        .min_h(px(28.))
                        .px(px(8.))
                        .flex()
                        .items_center()
                        .rounded(t.radius.sm)
                        .cursor_pointer()
                        .text_size(t.text.sm)
                        .text_color(if on { c.header_primary } else { c.text_normal })
                        .when(on, |d| {
                            d.bg(c.bg_active)
                                .font_weight(FontWeight::SEMIBOLD)
                                .border_l(px(3.))
                                .border_color(c.accent_text)
                        })
                        .hover(move |s| s.bg(c.bg_hover))
                        .on_click(cx.listener(move |this, _, _, cx| this.show(tab, cx)))
                        .child(Text::new(tab_label(tab)).resolve())
                        .into_any_element(),
                );
            }
        }
        if tabs.is_empty() {
            items.push(
                div()
                    .debug_selector(|| "settings-no-match".into())
                    .p(px(8.))
                    .text_size(t.text.sm)
                    .text_color(c.text_muted)
                    .child(Text::new(Key::SettingsNoMatch).resolve())
                    .into_any_element(),
            );
        }
        div()
            .w(px(224.))
            .flex_none()
            .flex()
            .flex_col()
            .px(px(8.))
            .py(px(10.))
            .border_r_1()
            .border_color(c.border)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(9.))
                    .px(px(8.))
                    .pt(px(6.))
                    .pb(px(10.))
                    .mb(px(8.))
                    .border_b_1()
                    .border_color(c.border)
                    .child(Avatar::new(name.clone(), px(32.)))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(c.header_primary)
                            .child(UserText::new(name).0),
                    ),
            )
            .child(
                div()
                    .id("settings-nav-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .children(items),
            )
            .child(div().my(px(8.)).h(px(1.)).bg(c.border))
            .when(signed_in, |d| {
                d.child(
                    div()
                        .id("settings-log-out")
                        .debug_selector(|| "settings-log-out".into())
                        .min_h(px(28.))
                        .px(px(8.))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .rounded(t.radius.sm)
                        .cursor_pointer()
                        .text_size(t.text.sm)
                        .text_color(c.red)
                        .hover(move |s| s.bg(c.bg_hover))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.confirm_log_out(window, cx);
                        }))
                        .child(icon(owncord_ui::kit::IconName::LogOut).size(px(16.)))
                        .child(Text::new(Key::LogOut).resolve()),
                )
            })
            .child(
                div()
                    .px(px(8.))
                    .pt(px(6.))
                    .text_size(t.text.xs)
                    .text_color(c.text_muted)
                    .child(
                        Text::new(Key::SettingsVersion)
                            .arg("version", self.actions.version())
                            .resolve(),
                    ),
            )
    }

    fn device_picker(&self, kind: DeviceKind, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let me = cx.entity().downgrade();
        let id = match kind {
            DeviceKind::AudioInput => "settings-input-device",
            DeviceKind::AudioOutput => "settings-output-device",
            DeviceKind::Camera => "settings-camera-device",
        };
        let mut items = vec![MenuItem::new(Text::new(Key::SettingsDeviceDefault), {
            let me = me.clone();
            move |_, cx| {
                me.update(cx, |s, cx| s.pick_device(kind, "", cx)).ok();
            }
        })];
        for d in self.devices.iter().filter(|d| d.kind == kind) {
            let (me, device) = (me.clone(), d.id.0.to_string());
            items.push(MenuItem::user(
                UserText::new(d.name.to_string()),
                move |_, cx| {
                    me.update(cx, |s, cx| s.pick_device(kind, &device, cx)).ok();
                },
            ));
        }
        div()
            .debug_selector(move || id.into())
            .max_w(px(320.))
            .child(
                Button::user(
                    id,
                    ButtonKind::Secondary,
                    UserText::new(self.device_label(kind, cx)),
                )
                .with_menu(items),
            )
    }

    /// Picks the theme `value` (a registry theme name).
    pub fn pick_theme(&mut self, value: &str, cx: &mut Context<Self>) {
        self.actions
            .store()
            .set(registry::THEME, SettingValue::Text(Arc::from(value)))
            .ok();
        cx.notify();
    }

    /// Picks the tile `step` places from the chosen one (arrow keys, as in
    /// a radio group) and moves the focus there.
    fn step_theme(&mut self, step: isize, window: &mut Window, cx: &mut Context<Self>) {
        let tiles = pages::THEME_TILES;
        let chosen = self.theme_choice();
        let at = tiles.iter().position(|(v, _)| *v == chosen).unwrap_or(0);
        let next = (at as isize + step).rem_euclid(tiles.len() as isize) as usize;
        self.pick_theme(tiles[next].0, cx);
        if let Some(h) = self.theme_focus.get(next) {
            window.focus(h, cx);
        }
    }

    /// Which theme tile has the focus, by its place in `pages::THEME_TILES`.
    #[must_use]
    pub fn theme_tile_focused(&self, window: &Window) -> Option<usize> {
        self.theme_focus.iter().position(|h| h.is_focused(window))
    }

    /// The theme the setting names now.
    #[must_use]
    pub fn theme_choice(&self) -> String {
        self.actions
            .store()
            .get(registry::THEME)
            .and_then(|v| v.as_text().map(str::to_owned))
            .unwrap_or_default()
    }

    /// One tile per theme: a small picture of its surfaces and accent over
    /// its name; the chosen one has an accent ring (the current client's
    /// radio cards).
    fn theme_tiles(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = *Theme::of(cx);
        let c = t.colors;
        let chosen = self.theme_choice();
        let picture = |p: ThemeTokens| {
            div()
                .flex_1()
                .h_full()
                .flex()
                .bg(p.colors.bg_tertiary)
                .child(div().w(px(14.)).h_full().bg(p.colors.bg_secondary))
                .child(
                    div()
                        .flex_1()
                        .p(px(5.))
                        .flex()
                        .flex_col()
                        .gap(px(3.))
                        .bg(p.colors.bg_primary)
                        .child(
                            div()
                                .h(px(4.))
                                .w(px(28.))
                                .rounded_full()
                                .bg(p.colors.text_normal),
                        )
                        .child(
                            div()
                                .h(px(4.))
                                .w(px(20.))
                                .rounded_full()
                                .bg(p.colors.text_muted),
                        )
                        .child(
                            div()
                                .h(px(6.))
                                .w(px(16.))
                                .rounded_full()
                                .bg(p.colors.accent),
                        ),
                )
        };
        let tiles = pages::THEME_TILES
            .iter()
            .enumerate()
            .map(|(i, &(value, label))| {
                let on = chosen == value;
                let focus = self.theme_focus[i].clone();
                let id = SharedString::from(format!("settings-theme-{value}"));
                let sel = id.to_string();
                let art = if value == "system" {
                    div()
                        .size_full()
                        .flex()
                        .child(picture(ThemeTokens::for_setting("dark", true)))
                        .child(picture(ThemeTokens::for_setting("light", false)))
                } else {
                    div()
                        .size_full()
                        .flex()
                        .child(picture(ThemeTokens::for_setting(value, true)))
                };
                div()
                    .id(id)
                    .debug_selector(move || sel.clone())
                    .w(px(112.))
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .cursor_pointer()
                    .track_focus(&focus)
                    .on_click(cx.listener(move |this, _, _, cx| this.pick_theme(value, cx)))
                    .on_key_down(
                        cx.listener(move |this, ev: &gpui::KeyDownEvent, window, cx| {
                            match ev.keystroke.key.as_str() {
                                "enter" | "space" => this.pick_theme(value, cx),
                                "left" | "up" => this.step_theme(-1, window, cx),
                                "right" | "down" => this.step_theme(1, window, cx),
                                _ => return,
                            }
                            cx.stop_propagation();
                        }),
                    )
                    .child(
                        div()
                            .h(px(64.))
                            .overflow_hidden()
                            .rounded(t.radius.sm)
                            .border_2()
                            .border_color(if on { c.accent } else { c.border })
                            .when(focus.is_focused(window), |d| d.border_color(c.accent_text))
                            .child(art),
                    )
                    .child(
                        div()
                            .text_size(t.text.sm)
                            .text_color(if on { c.header_primary } else { c.text_normal })
                            .when(on, |d| d.font_weight(FontWeight::SEMIBOLD))
                            .child(Text::new(label).resolve()),
                    )
            });
        div()
            .py(px(10.))
            .flex()
            .flex_wrap()
            .gap(px(12.))
            .children(tiles)
    }

    fn page(&self, tab: SettingsTab, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        match tab {
            SettingsTab::Appearance => {
                let tiles = self.theme_tiles(window, cx).into_any_element();
                vec![section(Key::SettingsTheme, [tiles], cx)]
            }
            SettingsTab::VoiceVideo => {
                let note = Some(Text::new(Key::SettingsDevicesNextCall).resolve());
                let input = self.device_picker(DeviceKind::AudioInput, cx);
                let output = self.device_picker(DeviceKind::AudioOutput, cx);
                vec![
                    section(
                        Key::SettingsDevices,
                        [
                            row(Key::SettingsInputDevice, note.clone(), input, cx),
                            row(Key::SettingsOutputDevice, note, output, cx),
                        ],
                        cx,
                    )
                    .into_any_element(),
                ]
            }
            SettingsTab::About => {
                let t = *Theme::of(cx);
                let value = |s: SharedString| {
                    div()
                        .text_size(t.text.sm)
                        .text_color(t.colors.text_muted)
                        .child(s)
                };
                vec![
                    section(
                        Key::SettingsAboutApp,
                        [
                            row(
                                Key::SettingsAboutVersion,
                                None,
                                value(self.actions.version()),
                                cx,
                            ),
                            row(
                                Key::SettingsAboutLicence,
                                None,
                                value(Text::new(Key::SettingsAboutLicenceValue).resolve()),
                                cx,
                            ),
                        ],
                        cx,
                    )
                    .into_any_element(),
                ]
            }
            _ => Vec::new(),
        }
    }
}

impl Render for SettingsWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(tab) = self.tab(cx) else {
            return div().id("settings-closed");
        };
        // A tab that is not built yet (a deep link, an old state) shows the
        // first one that is.
        let tab = if BUILT.contains(&tab) {
            tab
        } else {
            pages::FIRST
        };
        let t = *Theme::of(cx);
        let c = t.colors;
        let area = window.viewport_size();
        let (w, h) = window_size(f32::from(area.width), f32::from(area.height));
        let page = self.page(tab, window, cx);
        div()
            .id("settings-backdrop")
            .key_context(SETTINGS_CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &CloseSettings, _, cx| this.close(cx)))
            .on_action(cx.listener(|_, _: &FocusNext, window, cx| window.focus_next(cx)))
            .on_action(cx.listener(|_, _: &FocusPrev, window, cx| window.focus_prev(cx)))
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(c.bg_overlay)
            .child(
                div()
                    .debug_selector(|| "settings-window".into())
                    .w(Pixels::from(w))
                    .h(Pixels::from(h))
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .border_1()
                    .border_color(c.border)
                    .rounded(t.radius.sm)
                    .bg(c.bg_primary)
                    .text_color(c.text_normal)
                    .child(self.title_bar(tab, cx))
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .flex()
                            .child(self.nav(tab, window, cx))
                            .child(
                                div()
                                    .id("settings-page")
                                    .debug_selector(|| "settings-page".into())
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_y_scroll()
                                    .px(px(18.))
                                    .pt(px(16.))
                                    .pb(px(24.))
                                    .child(
                                        div()
                                            .mb(px(12.))
                                            .text_size(t.text.lg)
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(c.header_primary)
                                            .child(Text::new(tab_label(tab)).resolve()),
                                    )
                                    .children(page),
                            ),
                    ),
            )
            .child(self.overlay.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_window_keeps_the_deck_inset_and_fills_a_small_app() {
        assert_eq!(window_size(1920., 1080.), (1280., 960.));
        let (w, h) = window_size(1280., 800.);
        assert!((w - (1280. - 2. * 115.2)).abs() < 0.01, "{w}");
        assert!((h - (800. - 2. * 51.2)).abs() < 0.01, "{h}");
        assert_eq!(window_size(899., 800.), (899., 800.));
        assert_eq!(window_size(1280., 599.), (1280., 599.));
    }
}
