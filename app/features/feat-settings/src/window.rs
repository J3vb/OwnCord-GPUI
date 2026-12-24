//! The settings window (UI-15): a window over the app with a dimmed
//! backdrop. A 42 px title bar (breadcrumb, search, Esc chip, close), a
//! 224 px nav (who is signed in, USER SETTINGS, APP SETTINGS, Log out,
//! version) and the page. Sizes as the current client's Deck settings
//! (`Client/src/styles/app/deck-settings.css` in J3vb/OwnCord): at most
//! 1280 x 960, inset by `clamp(24, 9vw, 120)` and `clamp(24, 6.4vh, 60)`;
//! below 900 px wide or 600 px tall it fills the app. Where the nav does not
//! fit beside the page it folds into a row (`narrow`).

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, AnyView, App, AppContext as _, Context, Div, Entity, FocusHandle, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Render, ScrollHandle,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Task, Window, div,
    prelude::FluentBuilder as _, px,
};
use owncord_client::SettingValue;
use owncord_client::graphics::{CardProblem, GraphicsCard};
use owncord_client::my_uploads::UploadSort;
use owncord_client::settings::device_key;
use owncord_client::settings::registry::{self, SettingKind};
use owncord_client::types::{DeviceInfo, DeviceKind, SessionId, UserStatus};
use owncord_services::{Spot, ThemeDesk, member_picture};
use owncord_ui::Avatar;
use owncord_ui::color_field::ColorField;
use owncord_ui::components::status_label;
use owncord_ui::kit::{FocusTrapElement as _, icon};
use owncord_ui::scroll_bar::{Bar, WithBar as _};
use owncord_ui::theme::OWN_THEME;
use owncord_ui::{
    Button, ButtonKind, ConfirmDialog, FieldEvent, Key, MenuItem, OverlayHost, RowFocus,
    SliderField, Text, TextField, Theme, ThemeTokens, Toast, ToastKind, UserText, retention_text,
};
use owncord_viewmodel::{SettingsGroup, SettingsTab, ViewModels};

use crate::SettingsActions;
use crate::about::AboutPage;
use crate::account::{AccountPage, Hold};
use crate::actions::{CloseSettings, FindSetting, SETTINGS_CONTEXT};
use crate::advanced::AdvancedState;
use crate::controls::{level_at, level_place, slider_place};
use crate::diagnostics::{self, Controls, DiagnosticsPage};
use crate::keep_focus::Lost;
use crate::keybinds;
use crate::microphone::MicrophoneSettings;
use crate::my_uploads::UploadsPage;
use crate::narrow::{narrow, tight};
use crate::notifications::NotificationsPage;
use crate::own_themes::OwnThemes;
use crate::pages::{self, BUILT, row, section, tab_label};
use crate::privacy::PrivacyState;
use crate::privacy_page::PrivacyPage;
use crate::profile::ProfileEditor;
use crate::profile_page::ProfilePage;
use crate::search::{self, marked};
use crate::standing::Standing;
use crate::trusted_sites::TrustedSitesList;
use crate::voice_keys::VoiceKeys;
use crate::your_games::YourGames;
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

/// The least height of the settings window that keeps the sample chat above
/// the scrolled part, px.
const PIN_PREVIEW_MIN: f32 = 560.;

/// The name of `tab`'s row in the nav.
pub(crate) fn tab_row(tab: SettingsTab) -> gpui::ElementId {
    SharedString::from(format!("settings-tab-{}", tab.id())).into()
}

/// Where a guarded move goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Leave {
    To(SettingsTab),
    Close,
}

/// The settings window.
pub struct SettingsWindow {
    pub(crate) models: Entity<ViewModels>,
    pub(crate) actions: Rc<dyn SettingsActions>,
    pub(crate) search: TextField,
    /// The search field was asked for where only its icon has room.
    pub(crate) search_open: bool,
    /// The words the pages mark, as [`search::normalized`].
    pub(crate) query: String,
    pub(crate) focus: FocusHandle,
    /// What lost the focus last, till it has it again.
    pub(crate) lost: Option<Lost>,
    overlay: Entity<OverlayHost>,
    pub(crate) devices: Vec<DeviceInfo>,
    /// Whether the device list was read since the window opened.
    devices_read: bool,
    /// The list being read. A newer read takes its place, so an older one
    /// cannot land after it.
    reading: Task<()>,
    /// What had the focus before the window opened; it gets it back.
    back: Option<FocusHandle>,
    /// The keyboard in the nav: one stop, on the open page.
    pub(crate) tab_rows: RowFocus,
    /// Whether the folded nav shows its list.
    pub(crate) menu_open: bool,
    /// The row of that list the keyboard goes to once it is drawn.
    pub(crate) menu_enter: Option<SettingsTab>,
    /// The row the nav folds into, and its list.
    pub(crate) menu_focus: FocusHandle,
    pub(crate) list_focus: FocusHandle,
    /// One focus stop per theme tile, in `pages::THEME_TILES` order.
    theme_focus: Vec<FocusHandle>,
    /// The On and Off segments of each on/off setting.
    pub(crate) switch_focus: HashMap<&'static str, [FocusHandle; 2]>,
    /// The segments of each setting with a list of choices.
    pub(crate) choice_focus: HashMap<&'static str, Vec<FocusHandle>>,
    /// The accent swatches, in the page's order.
    pub(crate) accent_focus: Vec<FocusHandle>,
    /// Appearance > Your themes.
    pub(crate) own_themes: Entity<OwnThemes>,
    /// Advanced > Your games.
    pub(crate) your_games: Entity<YourGames>,
    /// The accent as text and sliders.
    pub(crate) accent_field: ColorField,
    /// The consent for other sites was taken back since the window opened.
    pub(crate) consent_reset: bool,
    /// Text & images: the trusted sites.
    pub(crate) trusted_sites: Entity<TrustedSitesList>,
    /// The slider of each number a page sets with one.
    pub(crate) sliders: HashMap<&'static str, SliderField>,
    /// The zoom level the slider was last moved to.
    pub(crate) zoom_shown: i64,
    /// The Notifications page.
    notifications: Entity<NotificationsPage>,
    /// Privacy & safety.
    privacy: Entity<PrivacyPage>,
    standing: Entity<Standing>,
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
    profile: Entity<ProfilePage>,
    /// The name over the tabs, as last drawn.
    own_name: Option<Arc<str>>,
    /// The microphone part of Voice & video; there only while that page
    /// shows, as it keeps the microphone open.
    microphone: Option<Entity<MicrophoneSettings>>,
    /// The About page, while it shows.
    about: Option<Entity<AboutPage>>,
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
        let list_focus = cx.focus_handle();
        let (members, servers) = {
            let m = models.read(cx);
            (m.shown_members().clone(), m.servers.clone())
        };
        let overlay = cx.new(OverlayHost::new);
        let profile = cx.new(|cx| {
            let (models, actions) = (models.clone(), Rc::clone(&actions));
            ProfilePage::new(models, actions, overlay.clone(), window, cx)
        });
        let privacy = cx.new(|cx| PrivacyPage::new(models.clone(), Rc::clone(&actions), cx));
        let scroll = ScrollHandle::new();
        let account = cx.new(|cx| {
            let (models, actions) = (models.clone(), Rc::clone(&actions));
            AccountPage::new(models, actions, scroll.clone(), window, cx)
        });
        let standing =
            cx.new(|cx| Standing::new(models.clone(), Rc::clone(&actions), overlay.clone(), cx));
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
        let own_themes = cx.new(|cx| OwnThemes::new(overlay.clone(), scroll.clone(), window, cx));
        let your_games = cx.new(|_| YourGames::new());
        let mut subs = vec![
            cx.observe(&your_games, |_, _, cx| cx.notify()),
            cx.observe(&own_themes, |_, _, cx| cx.notify()),
            cx.observe(&uploads, |_, _, cx| cx.notify()),
            cx.observe(&standing, |_, _, cx| cx.notify()),
            cx.observe(&diagnostics, |_, _, cx| cx.notify()),
            cx.observe(&profile, |_, _, cx| cx.notify()),
            cx.observe(&privacy, |_, _, cx| cx.notify()),
            cx.observe_in(&members, window, |this, _, window, cx| {
                this.sync_profile(window, cx);
                let m = this.models.read(cx);
                let name = (m.servers.read(cx).active()).and_then(|e| m.own_name(e, cx));
                let renamed = this.own_name != name;
                this.own_name = name;
                if renamed || this.shown_tab(cx) == Some(SettingsTab::Account) {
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
                // The list shows what is left; Enter picks the first of it.
                FieldEvent::Submit if narrow(cx) => {
                    if let Some(&first) = this.visible_tabs(cx).first() {
                        this.pick(first, window, cx);
                    }
                }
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
            cx.on_focus_lost(window, Self::keep_focus),
            cx.on_focus_out(&list_focus, window, |this, _, window, cx| {
                this.left_menu(window, cx);
            }),
            // A device may have come or gone behind another window.
            cx.observe_window_activation(window, |this, window, cx| {
                if window.is_window_active() && this.shown_tab(cx) == Some(SettingsTab::VoiceVideo)
                {
                    this.reload_devices(cx);
                }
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
        let mut sliders = HashMap::new();
        for key in pages::SLIDERS {
            let kind = registry::find(key).map(|d| &d.kind);
            if let Some(SettingKind::Level(levels)) = kind {
                let at = level_place(levels, actions.store().int(key));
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
            let slider = SliderField::new(*min, *max, 1, actions.store().int(key), cx);
            subs.push(
                slider.subscribe(window, cx, move |this: &mut Self, value, _, cx| {
                    this.actions.store().set(key, SettingValue::Int(value)).ok();
                    cx.notify();
                }),
            );
            sliders.insert(*key, slider);
        }
        let zoom_shown = actions.store().int(registry::ZOOM);
        let focus = cx.focus_handle();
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
            search_open: false,
            query: String::new(),
            tab_rows: RowFocus::within(focus.clone()),
            menu_open: false,
            menu_enter: None,
            menu_focus: cx.focus_handle(),
            list_focus,
            focus,
            lost: None,
            overlay,
            devices: Vec::new(),
            devices_read: false,
            reading: Task::ready(()),
            privacy,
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
            own_themes,
            your_games,
            consent_reset: false,
            trusted_sites: cx.new(|cx| TrustedSitesList::new(cx)),
            sliders,
            notifications,
            theme_focus: pages::THEME_TILES
                .iter()
                .map(|_| cx.focus_handle().tab_stop(true))
                .collect(),
            own_name: None,
            back: None,
            microphone: None,
            about: None,
            camera_preview: None,
            cards: (Vec::new(), None),
            advanced: AdvancedState::new(cx),
            scroll,
            scrolled: None,
            account,
            uploads,
            standing,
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
        self.devices_read = false;
        self.reload_devices(cx);
        self.reload_cards(cx);
        self.notifications.update(cx, |n, cx| n.opened(window, cx));
        self.read_import_offer(cx);
        self.read_launch_at_login(cx);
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
        self.profile.update(cx, |p, cx| p.discard(window, cx));
        self.privacy.update(cx, |p, _| p.forget());
        self.own_themes.update(cx, OwnThemes::close_editor);
        self.your_games.update(cx, YourGames::close);
        self.close_import(cx);
        self.lost = None;
        self.menu_open = false;
        self.search_open = false;
        if let Some(back) = self.back.take() {
            window.focus(&back, cx);
        }
    }

    /// Starts and stops the microphone part with its page, which reads the
    /// devices again as it opens.
    fn follow_microphone(&mut self, cx: &mut Context<Self>) {
        if self.shown_tab(cx) != Some(SettingsTab::VoiceVideo) {
            self.microphone = None;
        } else if self.microphone.is_none() {
            self.reload_devices(cx);
            let (models, actions) = (self.models.clone(), Rc::clone(&self.actions));
            self.microphone = Some(cx.new(|cx| MicrophoneSettings::new(models, actions, cx)));
        }
    }

    /// Reads the devices again. What was read before shows until then.
    pub(crate) fn reload_devices(&mut self, cx: &mut Context<Self>) {
        let task = self.actions.audio_devices(cx);
        self.reading = cx.spawn(async move |this, cx| {
            let devices = task.await;
            this.update(cx, |this, cx| {
                this.devices = devices;
                this.devices_read = true;
                this.keep_device_names();
                cx.notify();
            })
            .ok();
        });
    }

    /// The names of the picks, for when they are not connected: a pick may
    /// be older than its name, and a device can be renamed.
    fn keep_device_names(&self) {
        let store = self.actions.store();
        for d in &self.devices {
            if store.text(device_key(d.kind)) == *d.id.0 {
                store.pick_device(d.kind, &d.id.0, Some(&d.name));
            }
        }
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
        let shown = self.shown_tab(cx);
        if shown == Some(SettingsTab::Appearance) && self.own_themes.read(cx).dirty(cx) {
            self.ask_unsaved(Key::ThemeUnsavedBody, to, window, cx);
            return;
        }
        if shown != Some(SettingsTab::Account) {
            self.go(to, cx);
            return;
        }
        let me = cx.entity().downgrade();
        // A secret shown once costs most, so it is asked about first.
        let hold = self.account.read(cx).hold();
        let (title, body) = if hold == Hold::Setup {
            (Key::AccountSetupTitle, Key::AccountSetupBody)
        } else {
            (Key::AccountSecretTitle, Key::AccountSecretBody)
        };
        let dialog = match hold {
            Hold::Waiting => {
                Toast::new(ToastKind::Info, Text::new(Key::AccountSecretWait)).show(cx);
                return;
            }
            Hold::Secret | Hold::Setup => ConfirmDialog::ask(
                &self.overlay,
                "settings-secret",
                Text::new(title),
                vec![Text::new(body)],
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
            ),
            Hold::Free if !self.profile_dirty(cx) => {
                self.go(to, cx);
                return;
            }
            Hold::Free => {
                self.ask_unsaved(Key::UnsavedBody, to, window, cx);
                return;
            }
        };
        let stay = Text::new(Key::AccountSecretStay);
        dialog.update(cx, |d, cx| d.set_cancel_label(stay, cx));
    }

    /// Asks whether the edits on the open page may go before going `to`.
    fn ask_unsaved(&self, what: Key, to: Leave, window: &mut Window, cx: &mut Context<Self>) {
        let me = cx.entity().downgrade();
        let dialog = ConfirmDialog::ask(
            &self.overlay,
            "settings-unsaved",
            Text::new(Key::UnsavedTitle),
            vec![Text::new(what)],
            Text::new(Key::Discard),
            ButtonKind::Danger,
            move |window, cx| {
                me.update(cx, |s, cx| {
                    s.profile.update(cx, |p, cx| p.discard(window, cx));
                    s.go(to, cx);
                })
                .ok();
            },
            window,
            cx,
        );
        let stay = Text::new(Key::KeepEditing);
        dialog.update(cx, |d, cx| d.set_cancel_label(stay, cx));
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
        if narrow(cx) {
            // The list is where the pages that match are seen.
            self.menu_open = !query.is_empty();
        }
        search::mark(query, &self.scroll, cx);
        let tabs = self.visible_tabs(cx);
        let shown = self.shown_tab(cx);
        if let Some(&first) = tabs.first()
            && shown.is_some_and(|t| !tabs.contains(&t))
            && (shown != Some(SettingsTab::Account)
                || (self.account.read(cx).hold() == Hold::Free && !self.profile_dirty(cx)))
            && !self.own_themes.read(cx).dirty(cx)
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
        match picked {
            Some(tab) if narrow(cx) => self.open_menu(tab, cx),
            Some(tab) => self.show_in_nav(tab, window, cx),
            None => {}
        }
    }

    /// Shows `tab` and puts the keyboard on it in the nav; not when it asked
    /// about unsaved edits first.
    fn show_in_nav(&mut self, tab: SettingsTab, window: &mut Window, cx: &mut Context<Self>) {
        self.show(tab, window, cx);
        if self.tab(cx) == Some(tab) {
            self.tab_rows.focus(&tab_row(tab), window, cx);
        }
    }

    /// Up, Down, Home and End in the nav show another page. In the list of a
    /// folded nav, which covers the page, they only move the keyboard.
    pub(crate) fn nav_key(
        &mut self,
        ev: &gpui::KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let from = self.tab_rows.focused(window);
        if !self.tab_rows.on_key(ev, window, cx) {
            return;
        }
        cx.stop_propagation();
        if self.menu_open {
            return;
        }
        let to = self.tab_rows.focused(window);
        // A question about unsaved edits gives the keyboard back to where it
        // was, on the page that is still open.
        if let Some(from) = from {
            self.tab_rows.focus(&from, window, cx);
        }
        let tab = (SettingsTab::ALL.iter()).find(|t| to == Some(tab_row(**t)));
        if let Some(tab) = tab {
            self.show_in_nav(*tab, window, cx);
        }
    }

    /// Empties the search field and puts the focus in it.
    fn clear_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search.set_value("", window, cx);
        self.searched(cx);
        self.search.focus(window, cx);
    }

    /// Escape: the first one folds an open list of pages, clears a search
    /// field with words, or closes a game's name or the list of programs.
    fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.menu_open && self.search.is_focused(window, cx) {
            self.menu_open = false;
            cx.notify();
        } else if self.menu_open {
            self.fold_menu(window, cx);
        } else if self.search.is_focused(window, cx) && !self.search.value(cx).is_empty() {
            self.clear_search(window, cx);
        } else if self.your_games.update(cx, YourGames::close) {
            window.focus(&self.focus, cx);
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
        if self.shown_tab(cx) != Some(SettingsTab::About) {
            self.about = None;
        } else if self.about.is_none() {
            let actions = Rc::clone(&self.actions);
            self.about = Some(cx.new(|cx| AboutPage::new(actions, cx)));
        }
        let session = (self.shown_tab(cx) == Some(SettingsTab::Account))
            .then(|| self.active_session_id(cx))
            .flatten();
        self.account.update(cx, |a, cx| a.show(session, window, cx));
        let standing = (self.shown_tab(cx) == Some(SettingsTab::PrivacySafety))
            .then(|| self.active_session_id(cx))
            .flatten();
        self.standing.update(cx, |s, cx| s.show(standing, cx));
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
        self.own_themes.update(cx, OwnThemes::close_editor);
        self.your_games.update(cx, YourGames::close);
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
    pub fn shown_tab(&self, cx: &gpui::App) -> Option<SettingsTab> {
        self.tab(cx).map(|t| {
            let t = if BUILT.contains(&t) { t } else { pages::FIRST };
            if self.offers(t, cx) {
                t
            } else {
                pages::FIRST_SIGNED_OUT
            }
        })
    }

    /// The pages about an account need one: before a sign-in only the app's
    /// own settings are there.
    fn offers(&self, tab: SettingsTab, cx: &App) -> bool {
        tab.group() == SettingsGroup::App || self.active_session_id(cx).is_some()
    }

    /// The built tabs the search keeps, in nav order.
    #[must_use]
    pub fn visible_tabs(&self, cx: &gpui::App) -> Vec<SettingsTab> {
        let q = self.search.value(cx);
        BUILT
            .iter()
            .copied()
            .filter(|t| self.offers(*t, cx))
            .filter(|t| {
                pages::matches_but(*t, &q, |label| self.left_out(label))
                    || self.advanced.matches(*t, &q)
            })
            .collect()
    }

    /// Picks the device `id` (empty: the OS default) for `kind`.
    pub fn pick_device(&mut self, kind: DeviceKind, id: &str, cx: &mut Context<Self>) {
        let device = self
            .devices
            .iter()
            .find(|d| d.kind == kind && *d.id.0 == *id);
        let name = device.map(|d| &*d.name);
        self.actions.store().pick_device(kind, id, name);
        cx.notify();
    }

    /// The label of the device picked for `kind`.
    #[must_use]
    pub fn device_label(&self, kind: DeviceKind, cx: &gpui::App) -> SharedString {
        let _ = cx;
        let store = self.actions.store();
        let id = store.text(device_key(kind));
        if id.is_empty() {
            return Text::new(Key::SettingsDeviceDefault).resolve();
        }
        let kept = || store.device_name(kind).unwrap_or_else(|| id.clone());
        match self
            .devices
            .iter()
            .find(|d| d.kind == kind && *d.id.0 == id)
        {
            Some(d) => SharedString::from(d.name.to_string()),
            // Until the list is read, the pick shows as it is saved.
            None if !self.devices_read => kept().into(),
            None => Text::new(Key::SettingsDeviceMissing)
                .arg("name", kept())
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

    /// The field that searches the settings, as wide as its place.
    fn search_box(&self, cx: &mut Context<Self>) -> Div {
        let t = *Theme::of(cx);
        let c = t.colors;
        div()
            .debug_selector(|| "settings-search".into())
            .capture_key_down(cx.listener(Self::search_key))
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
                            .on_click(move |window, cx| {
                                me.update(cx, |s, cx| s.clear_search(window, cx)).ok();
                            }),
                        ),
                )
            })
    }

    fn title_bar(&self, tab: SettingsTab, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = *Theme::of(cx);
        let c = t.colors;
        let group = match tab.group() {
            SettingsGroup::User => Key::SettingsCrumbUser,
            SettingsGroup::App => Key::SettingsCrumbApp,
        };
        let name = div()
            .text_size(t.text.xs)
            .font_weight(FontWeight::BOLD)
            .text_color(c.header_primary)
            .child(Text::new(Key::Settings).resolve().to_uppercase());
        let bar = div()
            .h(px(42.))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(10.))
            .px(px(14.))
            .border_b_1()
            .border_color(c.border)
            .bg(c.bg_secondary);
        let bar = if !tight(cx) {
            bar.child(name)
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
                    self.search_box(cx)
                        .w(px(if narrow(cx) { 190. } else { 240. })),
                )
                .child(pages::key_chip("ESC", cx))
        } else if self.search_open || !self.query.is_empty() {
            bar.child(self.search_box(cx).flex_1().min_w_0())
        } else {
            let me = cx.entity().downgrade();
            let find = Button::icon(
                "settings-search-open",
                owncord_ui::kit::IconName::Search,
                Text::new(Key::SettingsSearch),
            )
            .on_click(move |window, cx| {
                me.update(cx, |s, cx| s.find(window, cx)).ok();
            });
            bar.child(name.flex_1()).child(
                div()
                    .debug_selector(|| "settings-search-open".into())
                    .child(find),
            )
        };
        bar.child(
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

    /// The user signed in, with the way to their profile.
    pub(crate) fn who(&self, cx: &mut Context<Self>) -> Div {
        let t = *Theme::of(cx);
        let c = t.colors;
        let m = self.models.read(cx);
        let name = m
            .servers
            .read(cx)
            .active()
            .and_then(|e| m.own_name(e, cx))
            .map(|n| SharedString::from(n.to_string()))
            .unwrap_or_default();
        let picture = m
            .servers
            .read(cx)
            .active()
            .and_then(|e| e.session.zip(e.user))
            .and_then(|(s, user)| member_picture(m, s, user, Spot("settings-user", 0), cx));
        let signed_in = self.active_session_id(cx).is_some();
        div()
            .flex()
            .items_center()
            .gap(px(9.))
            .px(px(8.))
            .pt(px(6.))
            .pb(px(10.))
            .child(Avatar::new(name.clone(), px(32.)).picture(picture))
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
                            owncord_ui::pressable(div().id("settings-edit-profile"), cx)
                                .debug_selector(|| "settings-edit-profile".into())
                                .cursor_pointer()
                                .text_size(t.text.xs)
                                .text_color(c.accent_text)
                                .hover(|s| s.underline())
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.pick(SettingsTab::Account, window, cx);
                                }))
                                .child(Text::new(Key::EditProfile).resolve()),
                        )
                    }),
            )
    }

    /// The heading of `group` and a row for each of its pages in `tabs`; none
    /// of it without one. Drawn between the `begin` and `end` of `tab_rows`.
    pub(crate) fn group_rows(
        &self,
        group: SettingsGroup,
        tabs: &[SettingsTab],
        active: SettingsTab,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let t = *Theme::of(cx);
        let c = t.colors;
        let heading = match group {
            SettingsGroup::User => Key::SettingsUserHeading,
            SettingsGroup::App => Key::SettingsAppHeading,
        };
        let height = px(if narrow(cx) { 32. } else { 28. });
        let mut items: Vec<AnyElement> = Vec::new();
        for tab in tabs.iter().copied().filter(|x| x.group() == group) {
            if items.is_empty() {
                items.push(
                    div()
                        .px(px(8.))
                        .pt(px(10.))
                        .pb(px(5.))
                        .text_size(t.text.xxs)
                        .font_weight(FontWeight::BOLD)
                        .text_color(c.text_muted)
                        .child(Text::new(heading).resolve().to_uppercase())
                        .into_any_element(),
                );
            }
            let on = tab == active;
            let id = tab_row(tab);
            let row = self.tab_rows.row(id.clone(), cx);
            items.push(
                row.on(div().id(id), cx)
                    .debug_selector(move || format!("settings-tab-{}", tab.id()))
                    .min_h(height)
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
                    .on_click(cx.listener(move |this, _, window, cx| this.pick(tab, window, cx)))
                    .child(Text::new(tab_label(tab)).resolve())
                    .into_any_element(),
            );
        }
        items
    }

    /// What the nav says when the search leaves no page.
    pub(crate) fn no_match(cx: &App) -> AnyElement {
        let t = *Theme::of(cx);
        div()
            .debug_selector(|| "settings-no-match".into())
            .p(px(8.))
            .text_size(t.text.sm)
            .text_color(t.colors.text_muted)
            .child(Text::new(Key::SettingsNoMatch).resolve())
            .into_any_element()
    }

    /// What stands under the pages: Log out and the version.
    pub(crate) fn menu_foot(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let t = *Theme::of(cx);
        let c = t.colors;
        let line = div().my(px(8.)).h(px(1.)).bg(c.border).into_any_element();
        let log_out = self.active_session_id(cx).map(|_| {
            owncord_ui::pressable(div().id("settings-log-out"), cx)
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
                    this.fold_menu(window, cx);
                    this.confirm_log_out(window, cx);
                }))
                .child(icon(owncord_ui::kit::IconName::LogOut).size(px(16.)))
                .child(Text::new(Key::LogOut).resolve())
                .into_any_element()
        });
        let version = div()
            .px(px(8.))
            .pt(px(6.))
            .text_size(t.text.xs)
            .text_color(c.text_muted)
            .child(
                Text::new(Key::SettingsVersion)
                    .arg("version", self.actions.version())
                    .resolve(),
            )
            .into_any_element();
        std::iter::once(line)
            .chain(log_out)
            .chain([version])
            .collect()
    }

    fn nav(&self, active: SettingsTab, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let c = Theme::of(cx).colors;
        let tabs = self.visible_tabs(cx);
        self.tab_rows.begin();
        let mut items = self.group_rows(SettingsGroup::User, &tabs, active, cx);
        items.extend(self.group_rows(SettingsGroup::App, &tabs, active, cx));
        self.tab_rows.end(Some(&tab_row(active)));
        if tabs.is_empty() {
            items.push(Self::no_match(cx));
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
            .child(self.who(cx).mb(px(8.)).border_b_1().border_color(c.border))
            .child(
                div()
                    .id("settings-nav-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .on_key_down(cx.listener(Self::nav_key))
                    .children(items)
                    .with_bar_of(self.tab_rows.scroll(), Bar::List),
            )
            .children(self.menu_foot(cx))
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

    /// Picks the theme `value` (a registry theme name), in place of one of
    /// the user's own.
    pub fn pick_theme(&mut self, value: &str, cx: &mut Context<Self>) {
        self.actions
            .store()
            .set(registry::THEME, SettingValue::Text(Arc::from(value)))
            .ok();
        if let Some(desk) = ThemeDesk::get(cx) {
            desk.update(cx, |d, cx| d.turn_off(cx));
        }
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
        let own = t.name == OWN_THEME;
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
                let on = !own && chosen == value;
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
                    .map(|d| {
                        if narrow(cx) {
                            // As many as fit, all of the same width.
                            d.flex_1().min_w(px(76.)).max_w(px(112.))
                        } else {
                            d.w(px(112.))
                        }
                    })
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
                            .when(focus.is_focused(window), |d| {
                                // Its edge is the accent, which can be the
                                // colour of the ring.
                                d.border_color(if on { c.header_primary } else { c.focus_ring })
                            })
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

    /// The privacy page asks the server when it shows.
    fn load_privacy_if_shown(&mut self, cx: &mut Context<Self>) {
        if self.shown_tab(cx) != Some(SettingsTab::PrivacySafety) {
            return;
        }
        if let Some(session) = self.active_session_id(cx) {
            self.privacy.update(cx, |p, cx| p.show(session, cx));
        }
    }

    fn active_session_id(&self, cx: &App) -> Option<SessionId> {
        self.models.read(cx).servers.read(cx).active()?.session
    }

    /// The profile editor (tests).
    pub fn profile<'a>(&self, cx: &'a App) -> &'a ProfileEditor {
        self.profile.read(cx).editor()
    }

    fn profile_dirty(&self, cx: &App) -> bool {
        self.profile(cx).dirty(cx)
    }

    /// Fills the profile fields from the signed-in user.
    fn sync_profile(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.profile.update(cx, |p, cx| p.sync(window, cx));
    }

    /// Picks a banner swatch.
    pub fn pick_banner(
        &mut self,
        color: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.profile
            .update(cx, |p, cx| p.pick_banner(color, window, cx));
    }

    /// The privacy page state (tests).
    #[must_use]
    pub fn privacy<'a>(&self, cx: &'a App) -> &'a PrivacyState {
        self.privacy.read(cx).state()
    }

    /// The names on the blocked list.
    #[must_use]
    pub fn blocked_names(&self, cx: &App) -> Vec<(SharedString, Option<SharedString>)> {
        self.privacy.read(cx).blocked_names(cx)
    }

    fn page(&self, tab: SettingsTab, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        match tab {
            SettingsTab::PrivacySafety => {
                let mut page = self.standing.update(cx, |s, cx| s.sections(cx));
                page.extend(self.privacy.update(cx, |p, cx| p.sections(window, cx)));
                page
            }
            SettingsTab::Notifications => vec![self.notifications.clone().into_any_element()],
            SettingsTab::Accessibility => accessibility::page(self, window, cx),
            SettingsTab::TextImages => text_images::page(self, window, cx),
            SettingsTab::StreamerMode => crate::streamer::page(self, window, cx),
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
                let username = (self.active_session_id(cx))
                    .map(|_| self.account.update(cx, |a, cx| a.username_row(cx)));
                let profile = (self.profile).update(cx, |p, cx| p.section(username, window, cx));
                let mut page = vec![profile];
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
                            pages::INPUT_DEVICE.row(input, cx),
                            pages::INPUT_VOLUME.row(input_volume, cx),
                            pages::OUTPUT_DEVICE.row(output, cx),
                            pages::OUTPUT_VOLUME.row(output_volume, cx),
                        ],
                        cx,
                    )
                    .into_any_element(),
                ]
                .into_iter()
                .chain(self.microphone.clone().map(IntoElement::into_any_element))
                .chain(std::iter::once(self.camera_section(window, cx)))
                .chain((self.actions.can_share_screens()).then(|| self.share_section(window, cx)))
                .collect()
            }
            SettingsTab::About => (self.about.clone())
                .map(IntoElement::into_any_element)
                .into_iter()
                .collect(),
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
        let Some(tab) = self.shown_tab(cx) else {
            return div().id("settings-closed").into_any_element();
        };
        self.follow_zoom(window, cx);
        self.give_focus_back(window, cx);
        let t = *Theme::of(cx);
        let c = t.colors;
        let area = window.viewport_size();
        let (w, h) = window_size(f32::from(area.width), f32::from(area.height));
        self.measure(w, window, cx);
        let folded = narrow(cx);
        let mut page = self.page(tab, window, cx);
        // The sample chat stays in sight while the page scrolls, where there
        // is room for both.
        let mut pinned =
            (tab == SettingsTab::Appearance).then(|| appearance::pinned(self, window, cx));
        if folded || h < PIN_PREVIEW_MIN {
            page.splice(0..0, pinned.take());
        }
        let page = div()
            .id("settings-page")
            .debug_selector(|| "settings-page".into())
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px(px(18.))
            .pb(px(24.))
            // The folded menu's row stands close over it.
            .when(folded, |d| d.pt(px(12.)))
            .children(page)
            .with_bar_of(&self.scroll, Bar::Page);
        let body = if folded {
            self.folded(tab, page, cx)
        } else {
            let title = div()
                .flex_none()
                .px(px(18.))
                .pb(px(12.))
                .text_size(t.text.lg)
                .font_weight(FontWeight::BOLD)
                .text_color(c.header_primary)
                .child(Text::new(tab_label(tab)).resolve());
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .child(self.nav(tab, cx))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .pt(px(16.))
                        .child(title)
                        .children(pinned.map(|p| div().flex_none().px(px(18.)).child(p)))
                        .child(page),
                )
        };
        div()
            .key_context(SETTINGS_CONTEXT)
            .on_action(cx.listener(|this, _: &CloseSettings, window, cx| this.escape(window, cx)))
            .on_action(cx.listener(|this, _: &FindSetting, window, cx| {
                // A dialog over the window keeps the keys.
                if this.overlay.read(cx).depth() == 0 {
                    this.find(window, cx);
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
                    .child(body),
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
