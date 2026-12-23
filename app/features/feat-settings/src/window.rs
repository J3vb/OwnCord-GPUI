//! The settings window (UI-15): a window over the app with a dimmed
//! backdrop. A 42 px title bar (breadcrumb, search, Esc chip, close), a
//! 224 px nav (who is signed in, USER SETTINGS, APP SETTINGS, Log out,
//! version) and the page. Sizes as the current client's Deck settings
//! (`Client/src/styles/app/deck-settings.css` in J3vb/OwnCord): at most
//! 1280 x 960, inset by `clamp(24, 9vw, 120)` and `clamp(24, 6.4vh, 60)`;
//! below 900 px wide or 600 px tall it fills the app.

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, AnyView, App, AppContext as _, Context, Entity, FocusHandle, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Render, ScrollHandle,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Window, div,
    prelude::FluentBuilder as _, px,
};
use owncord_client::SettingValue;
use owncord_client::graphics::{CardProblem, GraphicsCard};
use owncord_client::my_uploads::UploadSort;
use owncord_client::settings::registry::{self, SettingKind};
use owncord_client::types::{DeviceInfo, DeviceKind, SessionId, UserId, UserStatus};
use owncord_ui::color_field::ColorField;
use owncord_ui::components::{Avatar, status_label};
use owncord_ui::kit::{FocusTrapElement as _, icon};
use owncord_ui::theme::parse_hex;
use owncord_ui::{
    Button, ButtonKind, ConfirmDialog, FieldEvent, Key, MenuItem, OverlayHost, SliderField, Text,
    TextField, Theme, ThemeTokens, UserText, retention_text,
};
use owncord_viewmodel::{SettingsGroup, SettingsTab, ViewModels};

use crate::SettingsActions;
use crate::account::{AccountPage, Hold};
use crate::actions::{CloseSettings, FindSetting, SETTINGS_CONTEXT};
use crate::advanced::AdvancedState;
use crate::diagnostics::{self, Controls, DiagnosticsPage};
use crate::keybinds;
use crate::microphone::MicrophoneSettings;
use crate::my_uploads::UploadsPage;
use crate::notifications::NotificationsPage;
use crate::pages::{self, BUILT, row, section, tab_label};
use crate::privacy::{self, DmSwitch, Load, PrivacyState};
use crate::profile::{self, ProfileEditor, ProfileValues, SaveState};
use crate::search::{self, marked};
use crate::voice_keys::VoiceKeys;
use crate::{accessibility, appearance, text_images};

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

/// The number setting `key` now (0 for a key that is not a number).
fn int_setting(actions: &dyn SettingsActions, key: &str) -> i64 {
    (actions.store().get(key))
        .and_then(|v| v.as_int())
        .unwrap_or(0)
}

/// The place of `value` among `levels`, for a slider over them.
fn level_place(levels: &[i64], value: i64) -> i64 {
    let at = levels.iter().position(|l| *l == value).unwrap_or(0);
    i64::try_from(at).unwrap_or(0)
}

/// The level at `place`, the reverse of [`level_place`].
fn level_at(levels: &[i64], place: i64) -> i64 {
    let at = usize::try_from(place).unwrap_or(0);
    levels.get(at).or(levels.last()).copied().unwrap_or(0)
}

/// Where the slider of the number setting `key` stands.
fn slider_place(actions: &dyn SettingsActions, key: &str) -> i64 {
    let value = int_setting(actions, key);
    match registry::find(key).map(|d| &d.kind) {
        Some(SettingKind::Level(levels)) => level_place(levels, value),
        _ => value,
    }
}

/// The least height of the settings window that keeps the sample chat above
/// the scrolled part, px.
const PIN_PREVIEW_MIN: f32 = 560.;

/// The last part of a setting's key, which names its controls.
fn short_name(key: &'static str) -> &'static str {
    key.rsplit('.').next().unwrap_or(key)
}

/// What an On | Off control does with the value picked.
type SetSwitch = Rc<dyn Fn(&mut SettingsWindow, bool, &mut Context<SettingsWindow>)>;

/// Where a guarded move goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Leave {
    To(SettingsTab),
    Close,
}

/// The settings window.
pub struct SettingsWindow {
    models: Entity<ViewModels>,
    pub(crate) actions: Rc<dyn SettingsActions>,
    search: TextField,
    /// The words the pages mark, as [`search::normalized`].
    query: String,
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
    /// The On and Off segments of each on/off setting.
    switch_focus: HashMap<&'static str, [FocusHandle; 2]>,
    /// The segments of each setting with a list of choices.
    choice_focus: HashMap<&'static str, Vec<FocusHandle>>,
    /// The accent swatches, in the page's order.
    pub(crate) accent_focus: Vec<FocusHandle>,
    /// The accent as text and sliders.
    pub(crate) accent_field: ColorField,
    /// The consent for other sites was taken back since the window opened.
    pub(crate) consent_reset: bool,
    /// The slider of each number a page sets with one.
    sliders: HashMap<&'static str, SliderField>,
    /// The zoom level the slider was last moved to.
    zoom_shown: i64,
    /// The Notifications page.
    notifications: Entity<NotificationsPage>,
    /// Privacy & safety, for one session.
    privacy: PrivacyState,
    /// Counts privacy loads, so a late reply from an earlier one is dropped.
    privacy_gen: u64,
    /// The On and Off segments of the two DM switches.
    privacy_focus: [[FocusHandle; 2]; 2],
    /// Each blocked user's Unblock button.
    block_focus: HashMap<UserId, FocusHandle>,
    /// Advanced.
    pub(crate) advanced: AdvancedState,
    /// The page's scroll, back at the top when another tab shows.
    scroll: ScrollHandle,
    scrolled: Option<SettingsTab>,
    /// Account > Security and the username.
    account: Entity<AccountPage>,
    uploads: Entity<UploadsPage>,
    diagnostics: Entity<DiagnosticsPage>,
    voice_keys: Option<Entity<VoiceKeys>>,
    /// Newest and Largest.
    uploads_sort_focus: [FocusHandle; 2],
    /// Account > Profile.
    profile: ProfileEditor,
    /// The banner swatches: "No colour", each swatch, then a current
    /// colour that is not a swatch.
    banner_focus: Vec<FocusHandle>,
    /// The nav's Edit profile link.
    edit_profile_focus: FocusHandle,
    /// The microphone part of Voice & video; there only while that page
    /// shows, as it keeps the microphone open.
    microphone: Option<Entity<MicrophoneSettings>>,
    /// The look at the camera, while the user takes one.
    pub(crate) camera_preview: Option<AnyView>,
    /// The graphics cards to choose from, and why the picked one is not in
    /// use.
    pub(crate) cards: (Vec<GraphicsCard>, Option<CardProblem>),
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
        let (members, servers) = {
            let m = models.read(cx);
            (m.members.clone(), m.servers.clone())
        };
        let profile = ProfileEditor::new(window, cx);
        let scroll = ScrollHandle::new();
        let account = cx.new(|cx| {
            let (models, actions) = (models.clone(), Rc::clone(&actions));
            AccountPage::new(models, actions, scroll.clone(), window, cx)
        });
        let overlay = cx.new(OverlayHost::new);
        let uploads = cx.new(|cx| {
            let (models, actions) = (models.clone(), Rc::clone(&actions));
            UploadsPage::new(models, actions, overlay.clone(), window, cx)
        });
        let diagnostics = cx.new(|cx| {
            let (models, actions) = (models.clone(), Rc::clone(&actions));
            DiagnosticsPage::new(models, actions, cx)
        });
        let voice_keys = actions
            .voice_keys(cx)
            .map(|keys| cx.new(|cx| VoiceKeys::new(Rc::clone(&actions), keys, window, cx)));
        let mut subs = vec![
            // A closing window takes the fields along without leaving them.
            cx.on_release(|this: &mut Self, cx| this.profile.keep_draft(cx)),
            cx.observe(&uploads, |_, _, cx| cx.notify()),
            cx.observe(&diagnostics, |_, _, cx| cx.notify()),
            profile
                .name
                .subscribe(window, cx, |this: &mut Self, _: FieldEvent, _, cx| {
                    this.profile.edited();
                    cx.notify();
                }),
            profile
                .about
                .subscribe(window, cx, |this: &mut Self, _, _, cx| {
                    this.profile.edited();
                    cx.notify();
                }),
            cx.observe_in(&members, window, |this, _, window, cx| {
                this.sync_profile(window, cx);
                if this.shown_tab(cx) == Some(SettingsTab::Account) {
                    // The status can change while the page shows it.
                    cx.notify();
                }
            }),
            cx.observe_in(&servers, window, |this, _, window, cx| {
                this.sync_profile(window, cx);
                this.load_privacy_if_shown(cx);
                this.sync_pages(window, cx);
            }),
            search.subscribe(window, cx, |this: &mut Self, ev, window, cx| match ev {
                FieldEvent::Changed => this.searched(cx),
                FieldEvent::Submit if this.query.is_empty() => {}
                FieldEvent::Submit => this.enter_tabs(false, window, cx),
            }),
            cx.observe_in(&navigator, window, |this, navigator, window, cx| {
                let open = navigator.read(cx).settings().is_some();
                if open && !this.was_open {
                    this.opened(window, cx);
                } else if !open && this.was_open {
                    this.closed(window, cx);
                }
                this.was_open = open;
                if open && navigator.update(cx, |n, _| n.take_close_request()) {
                    this.close(window, cx);
                }
                this.follow_microphone(cx);
                this.follow_camera(cx);
                let shown = this.shown_tab(cx);
                if this.scrolled != shown {
                    this.scrolled = shown;
                    this.scroll.set_offset(gpui::Point::default());
                    search::mark(this.query.clone(), &this.scroll, cx);
                }
                this.load_privacy_if_shown(cx);
                this.sync_pages(window, cx);
                if this.shown_tab(cx) != Some(SettingsTab::Notifications) {
                    this.notifications.update(cx, |n, cx| n.stop_preview(cx));
                }
                cx.notify();
            }),
            // Its rows are drawn as part of this window's page.
            cx.observe_in(&account, window, |this, _, window, cx| {
                this.sync_pages(window, cx);
                cx.notify();
            }),
        ];
        let accent_field = ColorField::new(Text::new(Key::AppearanceAccentHex), window, cx);
        subs.extend(
            accent_field.subscribe(window, cx, |this: &mut Self, color, _, cx| {
                if color != this.text_setting(registry::ACCENT) {
                    this.set_text(registry::ACCENT, color, cx);
                }
            }),
        );
        subs.extend(profile.banner_field.subscribe(
            window,
            cx,
            |this: &mut Self, color, window, cx| {
                let color = Some(color).filter(|c| !c.is_empty());
                if color != this.profile.banner_color.as_deref() {
                    this.pick_banner(color, window, cx);
                }
            },
        ));
        let mut sliders = HashMap::new();
        for key in pages::SLIDERS {
            let kind = registry::find(key).map(|d| &d.kind);
            if let Some(SettingKind::Level(levels)) = kind {
                let at = level_place(levels, int_setting(&*actions, key));
                let last = i64::try_from(levels.len()).unwrap_or(1) - 1;
                let slider = SliderField::new(0, last, 1, at, cx);
                // Applied when the thumb is let go: a level that moves the
                // page under the mouse would drag the thumb along.
                subs.push(slider.subscribe_released(
                    window,
                    cx,
                    move |this: &mut Self, at, _, cx| {
                        this.set_int(key, level_at(levels, at), cx);
                    },
                ));
                sliders.insert(*key, slider);
                continue;
            }
            let Some(SettingKind::Int { min, max }) = kind else {
                continue;
            };
            let slider = SliderField::new(*min, *max, 1, int_setting(&*actions, key), cx);
            subs.push(
                slider.subscribe(window, cx, move |this: &mut Self, value, _, cx| {
                    this.actions.store().set(key, SettingValue::Int(value)).ok();
                    cx.notify();
                }),
            );
            sliders.insert(*key, slider);
        }
        let zoom_shown = int_setting(&*actions, registry::ZOOM);
        let notifications = {
            let (models, actions) = (models.clone(), Rc::clone(&actions));
            cx.new(|cx| NotificationsPage::new(models, actions, window, cx))
        };
        subs.extend((voice_keys.iter()).map(|k| cx.observe(k, |_, _, cx| cx.notify())));
        let mut this = Self {
            models,
            actions,
            zoom_shown,
            search,
            query: String::new(),
            focus: cx.focus_handle(),
            overlay,
            devices: Vec::new(),
            devices_read: false,
            tab_focus: SettingsTab::ALL
                .iter()
                .map(|_| cx.focus_handle().tab_stop(true))
                .collect(),
            privacy: PrivacyState::default(),
            privacy_gen: 0,
            privacy_focus: std::array::from_fn(|_| {
                std::array::from_fn(|_| cx.focus_handle().tab_stop(true))
            }),
            block_focus: HashMap::new(),
            switch_focus: registry::all()
                .iter()
                .filter(|d| d.kind == SettingKind::Bool)
                .map(|d| {
                    let focus = std::array::from_fn(|_| cx.focus_handle().tab_stop(true));
                    (d.key, focus)
                })
                .collect(),
            choice_focus: registry::all()
                .iter()
                .filter_map(|d| match d.kind {
                    SettingKind::Choice(ids) => {
                        let stop = |_| cx.focus_handle().tab_stop(true);
                        Some((d.key, ids.iter().map(stop).collect()))
                    }
                    _ => None,
                })
                .collect(),
            accent_focus: (0..appearance::ACCENT_CHOICES)
                .map(|_| cx.focus_handle().tab_stop(true))
                .collect(),
            accent_field,
            consent_reset: false,
            sliders,
            notifications,
            theme_focus: pages::THEME_TILES
                .iter()
                .map(|_| cx.focus_handle().tab_stop(true))
                .collect(),
            banner_focus: (0..=profile::BANNER_SWATCHES.len() + 1)
                .map(|_| cx.focus_handle().tab_stop(true))
                .collect(),
            edit_profile_focus: cx.focus_handle().tab_stop(true),
            back: None,
            microphone: None,
            camera_preview: None,
            cards: (Vec::new(), None),
            advanced: AdvancedState::default(),
            scroll,
            scrolled: None,
            account,
            uploads,
            diagnostics,
            voice_keys,
            uploads_sort_focus: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            profile,
            was_open: false,
            _subscriptions: subs,
        };
        if navigator.read(cx).settings().is_some() {
            this.was_open = true;
            this.opened(window, cx);
            this.sync_pages(window, cx);
            this.load_privacy_if_shown(cx);
            this.follow_microphone(cx);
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
        self.searched(cx);
        self.consent_reset = false;
        self.reload_devices(cx);
        self.notifications.update(cx, |n, cx| n.opened(window, cx));
        self.read_import_offer(cx);
        self.sync_profile(window, cx);
        self.show_saved_values(window, cx);
    }

    /// Where the thumb of `key`'s slider stands.
    #[must_use]
    pub fn slider_value(&self, key: &str, cx: &App) -> Option<i64> {
        self.sliders.get(key).map(|s| s.value(cx))
    }

    /// The sliders and the accent field hold their own copy of the value,
    /// which an import changes under them.
    pub(crate) fn show_saved_values(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for (key, slider) in &self.sliders {
            slider.set_value(slider_place(&*self.actions, key), window, cx);
        }
        let accent = self.text_setting(registry::ACCENT);
        self.accent_field.set_value(&accent, window, cx);
    }

    /// However it closed (Escape, the X, leaving for the sign-in screen):
    /// a dialog it showed goes too, and the focus goes back.
    fn closed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.overlay.update(cx, |o, cx| o.clear(cx));
        // Closed from outside (sign-out): the edits go with the session.
        self.profile.discard(window, cx);
        // Asked again on the next visit: another device may have changed it.
        self.privacy_gen += 1;
        self.privacy = PrivacyState::default();
        self.close_import(cx);
        if let Some(back) = self.back.take() {
            window.focus(&back, cx);
        }
    }

    /// Starts and stops the microphone part with its page.
    fn follow_microphone(&mut self, cx: &mut Context<Self>) {
        if self.shown_tab(cx) != Some(SettingsTab::VoiceVideo) {
            self.microphone = None;
        } else if self.microphone.is_none() {
            let (models, actions) = (self.models.clone(), Rc::clone(&self.actions));
            self.microphone = Some(cx.new(|cx| MicrophoneSettings::new(models, actions, cx)));
        }
    }

    fn reload_devices(&mut self, cx: &mut Context<Self>) {
        self.reload_cards(cx);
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

    /// Shows `tab`; leaving unsaved profile edits asks first (UI-16).
    pub fn show(&mut self, tab: SettingsTab, window: &mut Window, cx: &mut Context<Self>) {
        if self.tab(cx) == Some(tab) {
            return;
        }
        self.leave(Leave::To(tab), window, cx);
    }

    /// Closes the window (Escape, the X); unsaved profile edits ask first.
    pub fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.leave(Leave::Close, window, cx);
    }

    fn leave(&mut self, to: Leave, window: &mut Window, cx: &mut Context<Self>) {
        let on_account = self.shown_tab(cx) == Some(SettingsTab::Account);
        if !on_account {
            self.go(to, cx);
            return;
        }
        let me = cx.entity().downgrade();
        // A secret shown once costs most, so it is asked about first.
        let dialog = match self.account.read(cx).hold() {
            Hold::Waiting => return,
            Hold::Secret => {
                let dialog = ConfirmDialog::ask(
                    &self.overlay,
                    "settings-secret",
                    Text::new(Key::AccountSecretTitle),
                    vec![Text::new(Key::AccountSecretBody)],
                    Text::new(Key::AccountSecretClose),
                    ButtonKind::Danger,
                    move |window, cx| {
                        me.update(cx, |s, cx| {
                            s.account.update(cx, |a, cx| a.drop_secret(cx));
                            s.leave(to, window, cx);
                        })
                        .ok();
                    },
                    window,
                    cx,
                );
                (dialog, Key::AccountSecretStay)
            }
            Hold::Free if !self.profile.dirty(cx) => {
                self.go(to, cx);
                return;
            }
            Hold::Free => {
                let dialog = ConfirmDialog::ask(
                    &self.overlay,
                    "settings-unsaved",
                    Text::new(Key::UnsavedTitle),
                    vec![Text::new(Key::UnsavedBody)],
                    Text::new(Key::Discard),
                    ButtonKind::Danger,
                    move |window, cx| {
                        me.update(cx, |s, cx| {
                            s.profile.discard(window, cx);
                            s.go(to, cx);
                        })
                        .ok();
                    },
                    window,
                    cx,
                );
                (dialog, Key::KeepEditing)
            }
        };
        let (dialog, stay) = dialog;
        dialog.update(cx, |d, cx| d.set_cancel_label(Text::new(stay), cx));
    }

    /// The words in the search field changed: the pages mark them, and the
    /// open page follows the tabs that are left, unless that would lose
    /// something typed or shown once.
    fn searched(&mut self, cx: &mut Context<Self>) {
        let query = search::normalized(&self.search.value(cx));
        if query == self.query {
            return;
        }
        self.query.clone_from(&query);
        search::mark(query, &self.scroll, cx);
        let tabs = self.visible_tabs(cx);
        let shown = self.shown_tab(cx);
        if let Some(&first) = tabs.first()
            && shown.is_some_and(|t| !tabs.contains(&t))
            && (shown != Some(SettingsTab::Account)
                || (self.account.read(cx).hold() == Hold::Free && !self.profile.dirty(cx)))
        {
            self.go(Leave::To(first), cx);
        }
        cx.notify();
    }

    /// From the search field to the tabs it left: shows the first one (or
    /// the last) and moves the focus there. Without words, to the open tab.
    fn enter_tabs(&mut self, last: bool, window: &mut Window, cx: &mut Context<Self>) {
        let tabs = self.visible_tabs(cx);
        let picked = if self.query.is_empty() {
            self.shown_tab(cx)
        } else if last {
            tabs.last().copied()
        } else {
            tabs.first().copied()
        };
        let Some(tab) = picked else {
            return;
        };
        self.show(tab, window, cx);
        // Not when it asked about unsaved edits first.
        if self.tab(cx) == Some(tab)
            && let Some(at) = SettingsTab::ALL.iter().position(|x| *x == tab)
        {
            window.focus(&self.tab_focus[at], cx);
        }
    }

    /// Empties the search field and puts the focus in it.
    fn clear_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search.set_value("", window, cx);
        self.searched(cx);
        self.search.focus(window, cx);
    }

    /// Escape: the first one in a search field with words clears it.
    fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.search.is_focused(window, cx) && !self.search.value(cx).is_empty() {
            self.clear_search(window, cx);
        } else {
            self.close(window, cx);
        }
    }

    /// Up and Down in the search field, before it moves its caret.
    fn search_key(&mut self, ev: &gpui::KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if ev.keystroke.modifiers.modified() {
            return;
        }
        match ev.keystroke.key.as_str() {
            "down" => self.enter_tabs(false, window, cx),
            "up" => self.enter_tabs(true, window, cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    /// The account page follows the active session while its tab shows.
    fn sync_pages(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let session = (self.shown_tab(cx) == Some(SettingsTab::Account))
            .then(|| self.active_session_id(cx))
            .flatten();
        self.account.update(cx, |a, cx| a.show(session, window, cx));
        let files = (self.shown_tab(cx) == Some(SettingsTab::MyUploads))
            .then(|| self.active_session_id(cx))
            .flatten();
        self.uploads.update(cx, |u, cx| u.show(files, window, cx));
        let logs =
            (self.shown_tab(cx) == Some(SettingsTab::Logs)).then(|| self.active_session_id(cx));
        self.diagnostics.update(cx, |d, cx| d.show(logs, cx));
        if let Some(keys) = &self.voice_keys {
            let shown = self.shown_tab(cx) == Some(SettingsTab::Keybinds);
            keys.update(cx, |k, cx| k.show(shown, window, cx));
        }
        let navigator = self.models.read(cx).navigator.clone();
        // A request the page cannot take now waits until it can.
        if session.is_some()
            && !self.account.read(cx).locked()
            && navigator.update(cx, |n, _| n.take_devices_request())
        {
            self.account
                .update(cx, |a, cx| a.review_devices(window, cx));
        }
    }

    /// The account page (tests).
    #[must_use]
    pub fn account(&self) -> &Entity<AccountPage> {
        &self.account
    }

    /// My uploads with its Newest | Largest control.
    fn uploads_page(&self, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let sort = self.uploads.read(cx).sort();
        const SORTS: [UploadSort; 2] = [UploadSort::Newest, UploadSort::Largest];
        let options = [
            ("newest", Key::UploadsNewest),
            ("largest", Key::UploadsLargest),
        ];
        let at = SORTS.iter().position(|s| *s == sort).unwrap_or(0);
        let uploads = self.uploads.downgrade();
        let set: pages::SetSegment = Rc::new(move |i, _, cx| {
            let Some(sort) = SORTS.get(i) else {
                return;
            };
            uploads.update(cx, |u, cx| u.set_sort(*sort, cx)).ok();
        });
        let focus = &self.uploads_sort_focus;
        let sort = pages::segments("uploads", &options, focus, at, true, set, window, cx);
        (self.uploads).update(cx, |u, cx| u.page(sort, window, cx))
    }

    /// Diagnostics & logs with its two level controls and its switch.
    fn diagnostics_page(&self, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let controls = Controls {
            show: self.choice(registry::LOG_SHOW, diagnostics::SHOW, window, cx),
            level: self.choice(registry::LOG_MIN_LEVEL, diagnostics::LEVELS, window, cx),
            events: self.switch(registry::EVENT_LOG, window, cx),
        };
        (self.diagnostics).update(cx, |d, cx| d.page(controls, window, cx))
    }

    fn go(&mut self, to: Leave, cx: &mut Context<Self>) {
        let navigator = self.models.read(cx).navigator.clone();
        navigator.update(cx, |n, cx| {
            let changed = match to {
                Leave::To(tab) => n.open_settings(tab),
                Leave::Close => n.close_settings(),
            };
            if changed {
                cx.notify();
            }
        });
    }

    /// The tab drawn: the open one, or the first built one while the open
    /// one is not built.
    pub(crate) fn shown_tab(&self, cx: &gpui::App) -> Option<SettingsTab> {
        self.tab(cx)
            .map(|t| if BUILT.contains(&t) { t } else { pages::FIRST })
    }

    /// The signed-in user of the active server: session, user and member
    /// row.
    fn own_row(
        &self,
        cx: &gpui::App,
    ) -> Option<(SessionId, UserId, Arc<owncord_client::types::MemberRow>)> {
        let m = self.models.read(cx);
        let servers = m.servers.read(cx);
        let entry = servers.active()?;
        let (session, user) = (entry.session?, entry.user?);
        let members = m.members.read(cx);
        // The list may still hold another server's members.
        if members.session() != Some(session) {
            return None;
        }
        let row = members
            .members()
            .iter()
            .find(|x| x.user == user)
            .map(|x| Arc::clone(&x.row))?;
        Some((session, user, row))
    }

    /// Fills the profile fields from the user's row: for a new user, or
    /// when the server's copy changed and nothing is being edited.
    fn sync_profile(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((session, user, row)) = self.own_row(cx) else {
            return;
        };
        let values = ProfileValues {
            display_name: row.display_name.as_deref().unwrap_or("").to_owned(),
            about: row.about.as_deref().unwrap_or("").to_owned(),
            banner_color: row.banner_color.as_deref().map(str::to_owned),
        }
        .normalized();
        let who = (session, user);
        if self.profile.loaded_for != Some(who) {
            self.profile.take_draft(who, window, cx);
        }
        let fresh = self.profile.loaded_for != Some(who);
        if fresh || (!self.profile.dirty(cx) && self.profile.saved != values) {
            self.profile.load(who, values, window, cx);
            cx.notify();
        } else if self.profile.saved != values {
            // Saved elsewhere while edits are open: untouched fields take
            // the new values, edited ones stay.
            self.profile.rebase(values, window, cx);
            cx.notify();
        }
    }

    /// Picks the banner colour `color` (`None`: no colour).
    pub fn pick_banner(
        &mut self,
        color: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let color = color.map(str::to_owned);
        self.profile.show_banner(color, window, cx);
        self.profile.edited();
        cx.notify();
    }

    /// The profile editor (tests).
    #[must_use]
    pub fn profile(&self) -> &ProfileEditor {
        &self.profile
    }

    /// Sends the changed profile fields.
    pub fn save_profile(&mut self, cx: &mut Context<Self>) {
        let Some((session, user)) = self.profile.loaded_for else {
            return;
        };
        // Only for the account the fields were filled for, while its row
        // is known.
        if self.own_row(cx).map(|(s, u, _)| (s, u)) != Some((session, user)) {
            return;
        }
        if self.profile.state == SaveState::Saving || self.profile.field_problem(cx).is_some() {
            return;
        }
        let changes = self.profile.changes(cx);
        if changes.is_empty() {
            return;
        }
        let sent = self.profile.current(cx);
        self.profile.state = SaveState::Saving;
        cx.notify();
        let task = self.actions.update_profile(session, changes, cx);
        cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| {
                if this.profile.loaded_for.map(|(s, _)| s) != Some(session) {
                    return;
                }
                this.profile.state = match result {
                    Ok(()) => {
                        this.profile.saved = sent.normalized();
                        SaveState::Saved
                    }
                    Err(e) => SaveState::Failed(profile::save_problem(&e)),
                };
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// The built tabs the search keeps, in nav order.
    #[must_use]
    pub fn visible_tabs(&self, cx: &gpui::App) -> Vec<SettingsTab> {
        let q = self.search.value(cx);
        BUILT
            .iter()
            .copied()
            .filter(|t| pages::matches(*t, &q) || self.advanced.matches(*t, &q))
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

    /// The Notifications page (tests).
    pub fn notifications(&self) -> &Entity<NotificationsPage> {
        &self.notifications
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
                    .capture_key_down(cx.listener(Self::search_key))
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
                            .min_w_0()
                            .child(self.search.render_plain("settings-search-field".into())),
                    )
                    .when(!self.search.value(cx).is_empty(), |d| {
                        let me = cx.entity().downgrade();
                        d.child(
                            div()
                                .debug_selector(|| "settings-search-clear".into())
                                .child(
                                    Button::icon(
                                        "settings-search-clear",
                                        owncord_ui::kit::IconName::X,
                                        Text::new(Key::SettingsSearchClear),
                                    )
                                    .small()
                                    .on_click(
                                        move |window, cx| {
                                            me.update(cx, |s, cx| s.clear_search(window, cx)).ok();
                                        },
                                    ),
                                ),
                        )
                    }),
            )
            .child(pages::key_chip("ESC", cx))
            .child(
                div().debug_selector(|| "settings-close".into()).child(
                    Button::icon(
                        "settings-close",
                        owncord_ui::kit::IconName::X,
                        Text::new(Key::SettingsClose),
                    )
                    .on_click({
                        let me = cx.entity().downgrade();
                        move |window, cx| {
                            me.update(cx, |s, cx| s.close(window, cx)).ok();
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
                        .on_key_down(cx.listener(
                            move |this, ev: &gpui::KeyDownEvent, window, cx| {
                                if matches!(ev.keystroke.key.as_str(), "enter" | "space") {
                                    this.show(tab, window, cx);
                                    cx.stop_propagation();
                                }
                            },
                        ))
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
                        .on_click(
                            cx.listener(move |this, _, window, cx| this.show(tab, window, cx)),
                        )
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
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .truncate()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(c.header_primary)
                                    .child(UserText::new(name).0),
                            )
                            .when(signed_in, |d| {
                                d.child(
                                    div()
                                        .id("settings-edit-profile")
                                        .debug_selector(|| "settings-edit-profile".into())
                                        .track_focus(&self.edit_profile_focus)
                                        .cursor_pointer()
                                        .text_size(t.text.xs)
                                        .text_color(c.accent_text)
                                        .hover(|s| s.underline())
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.show(SettingsTab::Account, window, cx);
                                        }))
                                        .on_key_down(cx.listener(
                                            |this, ev: &gpui::KeyDownEvent, window, cx| {
                                                if matches!(
                                                    ev.keystroke.key.as_str(),
                                                    "enter" | "space"
                                                ) {
                                                    this.show(SettingsTab::Account, window, cx);
                                                    cx.stop_propagation();
                                                }
                                            },
                                        ))
                                        .child(Text::new(Key::EditProfile).resolve()),
                                )
                            }),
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

    /// The statuses to pick from, as in the user bar's menu.
    const STATUSES: [UserStatus; 4] = [
        UserStatus::Online,
        UserStatus::Idle,
        UserStatus::Dnd,
        UserStatus::Invisible,
    ];

    /// Shows the user as `status` on the server on screen.
    pub fn pick_status(&mut self, status: UserStatus, cx: &mut Context<Self>) {
        if let Some(session) = self.active_session_id(cx) {
            self.actions.set_status(session, status, cx);
        }
    }

    /// The status the page shows.
    #[must_use]
    pub fn status_shown(&self, cx: &App) -> UserStatus {
        let me = self.models.read(cx).own_member(cx);
        me.map(|m| m.status())
            .filter(|s| *s != UserStatus::Offline)
            .unwrap_or(UserStatus::Online)
    }

    /// "Show me as"; `None` while signed in nowhere.
    fn status_section(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.active_session_id(cx)?;
        let shown = self.status_shown(cx);
        let me = cx.entity().downgrade();
        let items = Self::STATUSES.map(|status| {
            let me = me.clone();
            MenuItem::new(Text::new(status_label(status)), move |_, cx| {
                me.update(cx, |s, cx| s.pick_status(status, cx)).ok();
            })
        });
        let id = "settings-status";
        let picker = div().debug_selector(move || id.into()).child(
            Button::new(id, ButtonKind::Secondary, Text::new(status_label(shown)))
                .caret()
                .with_menu(items.into()),
        );
        let note = Text::new(Key::StatusShowMeAsNote).resolve();
        let row = row(Key::StatusShowMeAs, Some(note), picker, cx);
        Some(section(Key::StatusHeading, [row], cx))
    }

    /// How long the server on screen keeps messages; `None` until it said
    /// so.
    fn retention_section(&self, cx: &App) -> Option<AnyElement> {
        let days = self
            .models
            .read(cx)
            .servers
            .read(cx)
            .active()?
            .retention_days?;
        let t = *Theme::of(cx);
        let note = div()
            .debug_selector(|| "settings-retention".into())
            .py(px(10.))
            .text_size(t.text.sm)
            .text_color(t.colors.text_muted)
            .child(marked(retention_text(days).resolve(), cx))
            .into_any_element();
        Some(section(Key::RetentionHeading, [note], cx))
    }

    pub(crate) fn device_picker(
        &self,
        kind: DeviceKind,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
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
    pub(crate) fn theme_tiles(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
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

    /// The banner choices: `None` (no colour), the swatches, and the
    /// current colour when it is none of them.
    fn banner_choices(&self) -> Vec<Option<String>> {
        let mut out: Vec<Option<String>> = vec![None];
        out.extend(
            profile::BANNER_SWATCHES
                .iter()
                .map(|s| Some((*s).to_owned())),
        );
        // The server's colour, so picking another swatch keeps it on offer.
        if let Some(c) = &self.profile.saved.banner_color
            && !profile::BANNER_SWATCHES.contains(&c.as_str())
        {
            out.push(Some(c.clone()));
        }
        out
    }

    fn banner_swatches(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = *Theme::of(cx);
        let c = t.colors;
        let chosen = self.profile.banner_color.clone();
        let swatches = self
            .banner_choices()
            .into_iter()
            .enumerate()
            .map(|(i, color)| {
                let on = color == chosen;
                let focus = self.banner_focus[i].clone();
                let name = color.clone().unwrap_or_else(|| "none".to_owned());
                let id =
                    SharedString::from(format!("settings-banner-{}", name.trim_start_matches('#')));
                let sel = id.to_string();
                let fill = color.as_deref().and_then(parse_hex);
                let (pick, key_pick) = (color.clone(), color.clone());
                div()
                    .id(id)
                    .debug_selector(move || sel.clone())
                    .size(px(32.))
                    .rounded_full()
                    .cursor_pointer()
                    .track_focus(&focus)
                    .border_2()
                    .border_color(if on { c.header_primary } else { c.border })
                    .when(focus.is_focused(window), |d| d.border_color(c.accent_text))
                    .flex()
                    .items_center()
                    .justify_center()
                    .map(|d| match fill {
                        Some(f) => d.bg(f),
                        None => d
                            .bg(c.bg_tertiary)
                            .text_color(c.text_muted)
                            .child(icon(owncord_ui::kit::IconName::X).size(px(14.))),
                    })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.pick_banner(pick.as_deref(), window, cx);
                    }))
                    .on_key_down(
                        cx.listener(move |this, ev: &gpui::KeyDownEvent, window, cx| {
                            if matches!(ev.keystroke.key.as_str(), "enter" | "space") {
                                this.pick_banner(key_pick.as_deref(), window, cx);
                                cx.stop_propagation();
                            }
                        }),
                    )
            })
            .collect::<Vec<_>>();
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .children(swatches)
            .child(self.profile.banner_field.render("settings-banner-hex", cx))
    }

    fn field_label(label: Key, counter: Text, cx: &App) -> impl IntoElement + use<> {
        let t = Theme::of(cx);
        div()
            .flex()
            .justify_between()
            .text_size(t.text.sm)
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(t.colors.text_normal)
                    .child(marked(Text::new(label).resolve(), cx)),
            )
            .child(
                div()
                    .text_size(t.text.xs)
                    .text_color(t.colors.text_muted)
                    .child(counter.resolve()),
            )
    }

    /// The preview card: banner strip, avatar, name, handle, about me.
    fn profile_preview(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = *Theme::of(cx);
        let c = t.colors;
        let v = self.profile.current(cx);
        let username = self
            .own_row(cx)
            .map(|(_, _, row)| row.username.to_string())
            .unwrap_or_default();
        let shown = if v.display_name.trim().is_empty() {
            username.clone()
        } else {
            v.display_name.clone()
        };
        let strip = v
            .banner_color
            .as_deref()
            .and_then(parse_hex)
            .unwrap_or(c.bg_tertiary);
        div()
            .debug_selector(|| "settings-profile-preview".into())
            .w(px(280.))
            .flex_none()
            .overflow_hidden()
            .rounded(t.radius.sm)
            .border_1()
            .border_color(c.border)
            .bg(c.bg_secondary)
            .child(div().h(px(56.)).bg(strip))
            .child(
                div()
                    .px(px(14.))
                    .pb(px(14.))
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(
                        div()
                            .mt(px(-24.))
                            .child(Avatar::new(shown.clone(), px(56.))),
                    )
                    .child(
                        div()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(c.header_primary)
                            .child(UserText::new(shown).0),
                    )
                    .child(
                        div().text_size(t.text.sm).text_color(c.text_muted).child(
                            Text::new(Key::ProfileHandle)
                                .arg("username", username)
                                .resolve(),
                        ),
                    )
                    .when(!v.about.trim().is_empty(), |d| {
                        d.child(
                            div()
                                .mt(px(8.))
                                .text_size(t.text.xs)
                                .font_weight(FontWeight::BOLD)
                                .text_color(c.text_muted)
                                .child(Text::new(Key::ProfileAbout).resolve().to_uppercase()),
                        )
                        .child(
                            div()
                                .text_size(t.text.sm)
                                .text_color(c.text_normal)
                                .child(UserText::new(v.about.clone()).0),
                        )
                    }),
            )
    }

    fn profile_page(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let v = self.profile.current(cx);
        let problem = self.profile.field_problem(cx);
        let dirty = self.profile.dirty(cx);
        let saving = self.profile.state == SaveState::Saving;
        let status = match self.profile.state {
            SaveState::Saving => Some((Key::ProfileSaving, c.text_muted)),
            SaveState::Saved => Some((Key::ProfileSaved, c.green)),
            SaveState::Failed(k) => Some((k, c.red)),
            SaveState::Idle => problem.map(|k| (k, c.red)),
        };
        let me = cx.entity().downgrade();
        let save = Button::new(
            "settings-profile-save",
            ButtonKind::Primary,
            Text::new(Key::ProfileSave),
        )
        .loading(saving)
        .disabled(!dirty || problem.is_some() || saving)
        .on_click(move |_, cx| {
            me.update(cx, |s, cx| s.save_profile(cx)).ok();
        });
        let fields = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(Self::field_label(
                        Key::ProfileDisplayName,
                        profile::name_counter(&v.display_name),
                        cx,
                    ))
                    .child(
                        div()
                            .debug_selector(|| "settings-profile-name".into())
                            .child(self.profile.name.render("settings-profile-name".into())),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(Self::field_label(
                        Key::ProfileAbout,
                        profile::about_counter(&v.about),
                        cx,
                    ))
                    .child(
                        div()
                            .debug_selector(|| "settings-profile-about".into())
                            .child(
                                self.profile
                                    .about
                                    .render_area("settings-profile-about".into()),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(
                        div()
                            .text_size(t.text.sm)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(c.text_normal)
                            .child(marked(Text::new(Key::ProfileBannerColour).resolve(), cx)),
                    )
                    .child(self.banner_swatches(window, cx)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(
                        div()
                            .debug_selector(|| "settings-profile-save".into())
                            .child(save),
                    )
                    .children(status.map(|(k, color)| {
                        div()
                            .debug_selector(|| "settings-profile-status".into())
                            .text_size(t.text.sm)
                            .text_color(color)
                            .child(Text::new(k).resolve())
                    })),
            )
            .child(
                div()
                    .text_size(t.text.xs)
                    .text_color(c.text_muted)
                    .child(Text::new(Key::ProfileLeaveHint).resolve()),
            );
        let body = div()
            .py(px(10.))
            .flex()
            .gap(px(20.))
            .child(fields)
            .child(self.profile_preview(cx))
            .into_any_element();
        let mut rows = vec![body];
        if self.active_session_id(cx).is_some() {
            rows.push(self.account.update(cx, |a, cx| a.username_row(cx)));
        }
        section(Key::ProfileHeading, rows, cx)
    }

    /// Sets the on/off setting `key`.
    pub fn set_switch(&mut self, key: &'static str, on: bool, cx: &mut Context<Self>) {
        self.actions.store().set(key, SettingValue::Bool(on)).ok();
        cx.notify();
    }

    /// A squared On | Off segmented control for the setting `key` (UI-15).
    pub(crate) fn switch(
        &self,
        key: &'static str,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let on = self.switch_on(key);
        let name = short_name(key);
        let set: SetSwitch = Rc::new(move |this, value, cx| this.set_switch(key, value, cx));
        match self.switch_focus.get(key) {
            Some(focus) => self.on_off(name, focus, on, true, set, window, cx),
            None => div().into_any_element(),
        }
    }

    /// Whether the on/off setting `key` is on.
    pub(crate) fn switch_on(&self, key: &str) -> bool {
        (self.actions.store().get(key))
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
    }

    /// The slider for the number setting `key` and its value (or `shown`,
    /// what the app draws when that differs), worded by `label` (`{value}`).
    pub(crate) fn slider(
        &self,
        key: &'static str,
        label: Key,
        shown: Option<i64>,
        cx: &App,
    ) -> AnyElement {
        let name = short_name(key);
        let value = shown.unwrap_or_else(|| int_setting(&*self.actions, key));
        div()
            .flex()
            .items_center()
            .gap(Theme::of(cx).space.s3)
            .children(self.sliders.get(key).map(|s| {
                div()
                    .debug_selector(move || format!("settings-{name}-slider"))
                    .w(px(180.))
                    .child(s.render())
            }))
            .child(self.value(name, label, value, cx))
            .into_any_element()
    }

    /// The zoom slider, the level under the thumb, and Reset.
    pub(crate) fn zoom_control(&self, cx: &mut Context<Self>) -> AnyElement {
        let zoomed = int_setting(&*self.actions, registry::ZOOM) != registry::DEFAULT_ZOOM;
        let under_thumb = (self.sliders.get(registry::ZOOM))
            .map(|s| level_at(registry::ZOOM_LEVELS, s.value(cx)));
        let reset = Button::new(
            "settings-zoom-reset",
            ButtonKind::Secondary,
            Text::new(Key::AppearanceZoomReset),
        )
        .disabled(!zoomed)
        .on_click({
            let this = cx.weak_entity();
            move |_, cx| {
                this.update(cx, |this, cx| {
                    this.set_int(registry::ZOOM, registry::DEFAULT_ZOOM, cx);
                })
                .ok();
            }
        });
        div()
            .flex()
            .items_center()
            .gap(Theme::of(cx).space.s3)
            .child(self.slider(registry::ZOOM, Key::SettingPercent, under_thumb, cx))
            .child(
                div()
                    .debug_selector(|| "settings-zoom-reset".into())
                    .child(reset),
            )
            .into_any_element()
    }

    /// Sets the number setting `key`; an invalid value changes nothing.
    fn set_int(&mut self, key: &'static str, value: i64, cx: &mut Context<Self>) {
        self.actions.store().set(key, SettingValue::Int(value)).ok();
        cx.notify();
    }

    /// Moves the zoom slider when the level changed another way (the keys,
    /// Reset); a thumb that is being dragged stays under the mouse.
    fn follow_zoom(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let level = int_setting(&*self.actions, registry::ZOOM);
        if self.zoom_shown != level {
            self.zoom_shown = level;
            if let Some(slider) = self.sliders.get(registry::ZOOM) {
                slider.set_value(level_place(registry::ZOOM_LEVELS, level), window, cx);
            }
        }
    }

    /// A number drawn as text, `settings-<name>-value` for tests.
    pub(crate) fn value(&self, name: &'static str, label: Key, value: i64, cx: &App) -> AnyElement {
        let t = Theme::of(cx);
        div()
            .debug_selector(move || format!("settings-{name}-value"))
            .min_w(px(48.))
            .text_right()
            .text_size(t.text.sm)
            .text_color(t.colors.text_muted)
            .child(Text::new(label).arg("value", value.to_string()).resolve())
            .into_any_element()
    }

    /// Sets the text setting `key`; an invalid value changes nothing.
    pub fn set_text(&mut self, key: &'static str, value: &str, cx: &mut Context<Self>) {
        let value = SettingValue::Text(Arc::from(value));
        self.actions.store().set(key, value).ok();
        cx.notify();
    }

    /// The text setting `key`.
    pub(crate) fn text_setting(&self, key: &str) -> String {
        (self.actions.store().get(key))
            .and_then(|v| v.as_text().map(str::to_owned))
            .unwrap_or_default()
    }

    /// A squared segmented control for the choice setting `key`
    /// (`settings-<name>-<value>`).
    pub(crate) fn choice(
        &self,
        key: &'static str,
        options: &[(&'static str, Key)],
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let chosen = self.text_setting(key);
        let at = options.iter().position(|(v, _)| *v == chosen).unwrap_or(0);
        let Some(focus) = self.choice_focus.get(key) else {
            return div().into_any_element();
        };
        let values: Vec<&'static str> = options.iter().map(|(v, _)| *v).collect();
        let me = cx.entity().downgrade();
        let set: pages::SetSegment = Rc::new(move |i, _, cx| {
            let Some(value) = values.get(i) else {
                return;
            };
            me.update(cx, |this, cx| this.set_text(key, value, cx)).ok();
        });
        pages::segments(short_name(key), options, focus, at, true, set, window, cx)
    }

    /// The On | Off control drawn for `name` (`settings-<name>-on|off`):
    /// `set` runs with the value picked; a disabled one shows its value
    /// and takes no input.
    #[allow(clippy::too_many_arguments, reason = "one drawing helper")]
    fn on_off(
        &self,
        name: &str,
        focus: &[FocusHandle; 2],
        on: bool,
        enabled: bool,
        set: SetSwitch,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let me = cx.entity().downgrade();
        let set: pages::SetSegment = Rc::new(move |i, _, cx| {
            me.update(cx, |this, cx| set(this, i == 0, cx)).ok();
        });
        pages::segments(
            name,
            pages::ON_OFF,
            focus,
            usize::from(!on),
            enabled,
            set,
            window,
            cx,
        )
    }

    /// Asks the server for the privacy page of the active session when it
    /// shows and has nothing for that session yet.
    fn load_privacy_if_shown(&mut self, cx: &mut Context<Self>) {
        if self.shown_tab(cx) != Some(SettingsTab::PrivacySafety) {
            return;
        }
        let Some(session) = self.active_session_id(cx) else {
            return;
        };
        if self.privacy.session == Some(session) {
            return;
        }
        self.privacy_gen += 1;
        self.privacy = PrivacyState::loading(session, self.privacy_gen);
        self.fetch_dm(session, cx);
        self.fetch_blocks(session, cx);
    }

    fn active_session_id(&self, cx: &App) -> Option<SessionId> {
        self.models.read(cx).servers.read(cx).active()?.session
    }

    fn fetch_dm(&mut self, session: SessionId, cx: &mut Context<Self>) {
        self.privacy.dm = Load::Loading;
        let task = self.actions.dm_privacy(session, cx);
        let generation = self.privacy.generation;
        cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| {
                if this.privacy.owns(session, generation) {
                    this.privacy.dm = privacy::loaded(result);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn fetch_blocks(&mut self, session: SessionId, cx: &mut Context<Self>) {
        self.privacy.blocks = Load::Loading;
        let task = self.actions.blocked_users(session, cx);
        let generation = self.privacy.generation;
        cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| {
                if this.privacy.owns(session, generation) {
                    this.privacy.blocks = privacy::loaded(result);
                    this.ensure_block_focus(cx);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn ensure_block_focus(&mut self, cx: &mut Context<Self>) {
        if let Load::Ready(users) = &self.privacy.blocks {
            for user in users {
                self.block_focus
                    .entry(*user)
                    .or_insert_with(|| cx.focus_handle().tab_stop(true));
            }
        }
    }

    /// Changes one DM switch: the server's answer becomes the shown value;
    /// a refusal leaves the last confirmed one and says why.
    pub fn set_dm_switch(&mut self, which: DmSwitch, on: bool, cx: &mut Context<Self>) {
        let (Some(session), Load::Ready(current)) = (self.privacy.session, &self.privacy.dm) else {
            return;
        };
        if self.privacy.saving {
            return;
        }
        let next = PrivacyState::with_switch(*current, which, on);
        if next == *current {
            return;
        }
        self.privacy.saving = true;
        self.privacy.dm_problem = None;
        cx.notify();
        let task = self.actions.set_dm_privacy(session, next, cx);
        let generation = self.privacy.generation;
        cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| {
                if !this.privacy.owns(session, generation) {
                    return;
                }
                this.privacy.saving = false;
                match result {
                    Ok(stored) => this.privacy.dm = Load::Ready(stored),
                    Err(e) => this.privacy.dm_problem = Some(privacy::change_problem(&e)),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Unblocks `user`; the row goes once the server agrees.
    pub fn unblock(&mut self, user: UserId, cx: &mut Context<Self>) {
        let Some(session) = self.privacy.session else {
            return;
        };
        if self.privacy.unblocking.contains(&user) {
            return;
        }
        self.privacy.unblocking.push(user);
        self.privacy.blocks_problem = None;
        cx.notify();
        let task = self.actions.unblock(session, user, cx);
        let generation = self.privacy.generation;
        cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| {
                if !this.privacy.owns(session, generation) {
                    return;
                }
                this.privacy.unblocking.retain(|u| *u != user);
                match result {
                    Ok(()) => {
                        if let Load::Ready(users) = &mut this.privacy.blocks {
                            users.retain(|u| *u != user);
                        }
                    }
                    Err(e) => {
                        this.privacy.blocks_problem = Some(privacy::change_problem(&e));
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// The privacy page state (tests).
    #[must_use]
    pub fn privacy(&self) -> &PrivacyState {
        &self.privacy
    }

    fn status_line(key: Key, color: gpui::Hsla, cx: &App) -> AnyElement {
        div()
            .py(px(6.))
            .text_size(Theme::of(cx).text.sm)
            .text_color(color)
            .child(Text::new(key).resolve())
            .into_any_element()
    }

    fn retry(
        id: &'static str,
        cx: &mut Context<Self>,
        again: fn(&mut Self, SessionId, &mut Context<Self>),
    ) -> AnyElement {
        let me = cx.entity().downgrade();
        div()
            .debug_selector(move || id.into())
            .child(
                Button::new(id, ButtonKind::Secondary, Text::new(Key::PrivacyRetry)).on_click(
                    move |_, cx| {
                        me.update(cx, |this, cx| {
                            if let Some(s) = this.privacy.session {
                                again(this, s, cx);
                                cx.notify();
                            }
                        })
                        .ok();
                    },
                ),
            )
            .into_any_element()
    }

    fn dm_section(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let c = Theme::of(cx).colors;
        let rows: Vec<AnyElement> = match &self.privacy.dm {
            Load::Unavailable => return None,
            Load::Idle | Load::Loading => {
                vec![Self::status_line(Key::PrivacyDmLoading, c.text_muted, cx)]
            }
            Load::Failed => vec![
                Self::status_line(Key::PrivacyDmLoadFailed, c.red, cx),
                Self::retry("settings-dm-retry", cx, Self::fetch_dm),
            ],
            Load::Ready(v) => {
                let v = *v;
                let enabled = !self.privacy.saving;
                let allow: SetSwitch =
                    Rc::new(|this, on, cx| this.set_dm_switch(DmSwitch::AllowMemberDms, on, cx));
                let requests: SetSwitch =
                    Rc::new(|this, on, cx| this.set_dm_switch(DmSwitch::MessageRequests, on, cx));
                let allow = self.on_off(
                    "allow-member-dms",
                    &self.privacy_focus[0],
                    v.allow_member_dms,
                    enabled,
                    allow,
                    window,
                    cx,
                );
                let requests_desc = if v.allow_member_dms {
                    Key::PrivacyRequestsDesc
                } else {
                    Key::PrivacyRequestsDisabled
                };
                let requests = self.on_off(
                    "message-requests",
                    &self.privacy_focus[1],
                    v.message_requests,
                    enabled && v.allow_member_dms,
                    requests,
                    window,
                    cx,
                );
                let mut rows = vec![
                    row(
                        Key::PrivacyAllowDms,
                        Some(Text::new(Key::PrivacyAllowDmsDesc).resolve()),
                        allow,
                        cx,
                    ),
                    row(
                        Key::PrivacyRequests,
                        Some(Text::new(requests_desc).resolve()),
                        requests,
                        cx,
                    ),
                ];
                if let Some(k) = self.privacy.dm_problem {
                    rows.push(Self::status_line(k, c.red, cx));
                }
                rows
            }
        };
        Some(section(Key::PrivacyDmHeading, rows, cx))
    }

    /// The name of `user` and, when a nickname hides it, "@username".
    fn blocked_name(&self, user: UserId, cx: &App) -> (SharedString, Option<SharedString>) {
        let m = self.models.read(cx);
        let members = m.members.read(cx);
        members
            .members()
            .iter()
            .find(|x| x.user == user && members.session() == self.privacy.session)
            .map_or_else(
                || (Text::new(Key::PrivacyUnknownUser).resolve(), None),
                |x| {
                    let handle = (x.row.username != x.row.name)
                        .then(|| SharedString::from(format!("@{}", x.row.username)));
                    (SharedString::from(x.row.name.to_string()), handle)
                },
            )
    }

    /// The blocked users as listed: name and "@username" (tests).
    pub fn blocked_names(&self, cx: &App) -> Vec<(SharedString, Option<SharedString>)> {
        match &self.privacy.blocks {
            Load::Ready(users) => users.iter().map(|u| self.blocked_name(*u, cx)).collect(),
            _ => Vec::new(),
        }
    }

    fn blocks_section(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = *Theme::of(cx);
        let c = t.colors;
        let rows: Vec<AnyElement> = match &self.privacy.blocks {
            Load::Unavailable => return None,
            Load::Idle | Load::Loading => vec![Self::status_line(
                Key::PrivacyBlockedLoading,
                c.text_muted,
                cx,
            )],
            Load::Failed => vec![
                Self::status_line(Key::PrivacyBlockedLoadFailed, c.red, cx),
                Self::retry("settings-blocked-retry", cx, Self::fetch_blocks),
            ],
            Load::Ready(users) if users.is_empty() => {
                vec![Self::status_line(
                    Key::PrivacyBlockedEmpty,
                    c.text_muted,
                    cx,
                )]
            }
            Load::Ready(users) => {
                let mut rows: Vec<AnyElement> = users
                    .iter()
                    .map(|&user| {
                        let (name, handle) = self.blocked_name(user, cx);
                        let busy = self.privacy.unblocking.contains(&user);
                        let me = cx.entity().downgrade();
                        let id = SharedString::from(format!("settings-unblock-{}", user.get()));
                        let sel = id.to_string();
                        let mut button = Button::new(
                            id.clone(),
                            ButtonKind::Secondary,
                            Text::new(Key::PrivacyUnblock),
                        )
                        .loading(busy)
                        .disabled(busy)
                        .on_click(move |_, cx| {
                            me.update(cx, |this, cx| this.unblock(user, cx)).ok();
                        });
                        if let Some(h) = self.block_focus.get(&user) {
                            button = button.track_focus(h);
                        }
                        div()
                            .min_h(px(42.))
                            .py(px(6.))
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .child(Avatar::new(name.clone(), px(28.)))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .items_baseline()
                                    .gap(px(8.))
                                    .child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .text_color(c.text_normal)
                                            .child(UserText::new(name).0),
                                    )
                                    .children(handle.map(|h| {
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(t.text.xs)
                                            .text_color(c.text_muted)
                                            .child(UserText::new(h).0)
                                    })),
                            )
                            .child(div().debug_selector(move || sel.clone()).child(button))
                            .into_any_element()
                    })
                    .collect();
                if let Some(k) = self.privacy.blocks_problem {
                    rows.push(Self::status_line(k, c.red, cx));
                }
                rows
            }
        };
        let mut all = vec![
            div()
                .py(px(6.))
                .text_size(t.text.xs)
                .text_color(c.text_muted)
                .child(marked(Text::new(Key::PrivacyBlockedDesc).resolve(), cx))
                .into_any_element(),
        ];
        all.extend(rows);
        Some(section(Key::PrivacyBlockedHeading, all, cx))
    }

    fn page(&self, tab: SettingsTab, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        match tab {
            SettingsTab::PrivacySafety => self
                .dm_section(window, cx)
                .into_iter()
                .chain(self.blocks_section(cx))
                .collect(),
            SettingsTab::Notifications => vec![self.notifications.clone().into_any_element()],
            SettingsTab::Accessibility => accessibility::page(self, window, cx),
            SettingsTab::TextImages => text_images::page(self, window, cx),
            SettingsTab::Keybinds => {
                let mut page = (self.voice_keys.as_ref())
                    .map(|k| k.update(cx, |k, cx| k.sections(cx)))
                    .unwrap_or_default();
                page.extend(keybinds_page(self.voice_keys.is_some(), cx));
                page
            }
            SettingsTab::Advanced => self.advanced_page(window, cx),
            SettingsTab::MyUploads => self.uploads_page(window, cx),
            SettingsTab::Logs => self.diagnostics_page(window, cx),
            SettingsTab::Account => {
                let mut page = vec![self.profile_page(window, cx)];
                let mut account = self.account.update(cx, |a, cx| a.sections(cx));
                // Deleting the account stays last.
                let end = account.len().saturating_sub(1);
                let extra = self
                    .status_section(cx)
                    .into_iter()
                    .chain(self.retention_section(cx));
                account.splice(end..end, extra);
                page.extend(account);
                page
            }
            SettingsTab::Appearance => appearance::page(self, window, cx),
            SettingsTab::VoiceVideo => {
                let input = self.device_picker(DeviceKind::AudioInput, cx);
                let output = self.device_picker(DeviceKind::AudioOutput, cx);
                let volume = |key| self.slider(key, Key::SettingPercent, None, cx);
                let input_volume = volume(registry::INPUT_VOLUME);
                let output_volume = volume(registry::OUTPUT_VOLUME);
                vec![
                    section(
                        Key::SettingsDevices,
                        [
                            row(Key::SettingsInputDevice, None, input, cx),
                            row(Key::SettingsInputVolume, None, input_volume, cx),
                            row(Key::SettingsOutputDevice, None, output, cx),
                            row(Key::SettingsOutputVolume, None, output_volume, cx),
                        ],
                        cx,
                    )
                    .into_any_element(),
                ]
                .into_iter()
                .chain(self.microphone.clone().map(IntoElement::into_any_element))
                .chain(std::iter::once(self.camera_section(window, cx)))
                .collect()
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

/// The Keybinds page's shortcuts: each group with a key. With the voice keys
/// on the page, their section has the ones of a call.
fn keybinds_page(voice_keys: bool, cx: &App) -> Vec<AnyElement> {
    keybinds::GROUPS
        .iter()
        .filter(|g| !(voice_keys && g.title == Key::KeybindsCommunication))
        .filter_map(|group| {
            let rows = shortcut_rows(group, cx);
            (!rows.is_empty()).then(|| section(group.title, rows, cx))
        })
        .collect()
}

/// The rows of `group` that have a key, each with its key chips.
pub(crate) fn shortcut_rows(group: &keybinds::ShortcutGroup, cx: &App) -> Vec<AnyElement> {
    group
        .rows
        .iter()
        .filter_map(|r| {
            let chips = keybinds::chips(r.keys, cx);
            if chips.is_empty() {
                return None;
            }
            let control = div()
                .debug_selector(move || format!("keybind-{:?}", r.label))
                .flex()
                .items_center()
                .gap(px(4.))
                .children(chips.into_iter().map(|k| pages::key_chip(k, cx)));
            let note = r.note.map(|n| Text::new(n).resolve());
            Some(row(r.label, note, control, cx))
        })
        .collect()
}

impl Render for SettingsWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(tab) = self.tab(cx) else {
            return div().id("settings-closed").into_any_element();
        };
        self.follow_zoom(window, cx);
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
        let mut page = self.page(tab, window, cx);
        // The sample chat stays in sight while the page scrolls, where there
        // is room for both.
        let mut pinned = (tab == SettingsTab::Appearance)
            .then(|| appearance::preview(self.models.read(cx), window, cx));
        if h < PIN_PREVIEW_MIN {
            page.splice(0..0, pinned.take());
        }
        div()
            .key_context(SETTINGS_CONTEXT)
            .on_action(cx.listener(|this, _: &CloseSettings, window, cx| this.escape(window, cx)))
            .on_action(cx.listener(|this, _: &FindSetting, window, cx| {
                // A dialog over the window keeps the keys.
                if this.overlay.read(cx).depth() == 0 {
                    this.search.focus_all(window, cx);
                }
            }))
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(c.bg_overlay)
            // A click beside the window closes it. Not on the root itself:
            // it has the focus, and Enter would count as a click there.
            .child(
                div()
                    .id("settings-outside")
                    .absolute()
                    .inset_0()
                    .on_click(cx.listener(|this, _, window, cx| this.close(window, cx))),
            )
            .child(
                div()
                    .debug_selector(|| "settings-window".into())
                    .occlude()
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
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .pt(px(16.))
                                    .child(
                                        div()
                                            .flex_none()
                                            .px(px(18.))
                                            .pb(px(12.))
                                            .text_size(t.text.lg)
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(c.header_primary)
                                            .child(Text::new(tab_label(tab)).resolve()),
                                    )
                                    .children(
                                        pinned.map(|p| div().flex_none().px(px(18.)).child(p)),
                                    )
                                    .child(
                                        div()
                                            .id("settings-page")
                                            .debug_selector(|| "settings-page".into())
                                            .flex_1()
                                            .min_h_0()
                                            .overflow_y_scroll()
                                            .track_scroll(&self.scroll)
                                            .px(px(18.))
                                            .pb(px(24.))
                                            .children(page),
                                    ),
                            ),
                    ),
            )
            .child(self.overlay.clone())
            // Tab stays in the settings window.
            .focus_trap("settings-backdrop", &self.focus)
            .into_any_element()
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
