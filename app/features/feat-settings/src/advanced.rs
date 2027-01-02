//! Advanced (UI-15): the switches, the import from the current client again
//! (UI-34) and the clear buttons. The current client's other rows join once this
//! client can do what they say (no dead UI).

use std::rc::Rc;
use std::time::Duration;

use gpui::{
    AnyElement, App, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    Styled as _, Task, Window, div, px,
};
use owncord_client::games::SEES_GAMES;
use owncord_client::settings::registry;
use owncord_ui::import_card::{self, ImportCard, ImportServer};
use owncord_ui::{Button, ButtonKind, Key, Text};
use owncord_viewmodel::SettingsTab;

use crate::controls::{SetSwitch, on_off};
use crate::pages::{Setting, row, section};
use crate::window::SettingsWindow;

const DEVELOPER_MODE: Setting = Setting::noted(
    registry::DEVELOPER_MODE,
    Key::DeveloperMode,
    Key::DeveloperModeDesc,
);
const SERVER_DISCOVERY: Setting = Setting::noted(
    registry::SERVER_DISCOVERY,
    Key::ServerDiscovery,
    Key::ServerDiscoveryDesc,
);
/// Kept by the system, not in the settings file.
const LAUNCH_AT_LOGIN: Setting = Setting::noted("", Key::LaunchAtLogin, Key::LaunchAtLoginDesc);
const CLOSE_TO_TRAY: Setting = Setting::noted(
    registry::CLOSE_TO_TRAY,
    Key::CloseToTray,
    Key::CloseToTrayDesc,
);
const START_MINIMIZED: Setting = Setting::noted(
    registry::START_MINIMIZED,
    Key::StartMinimized,
    Key::StartMinimizedDesc,
);

const CLEARS: [(Clear, Setting); 3] = [
    (
        Clear::Images,
        Setting::noted("", Key::ClearImages, Key::ClearImagesDesc),
    ),
    (
        Clear::Logs,
        Setting::noted("", Key::ClearLogs, Key::ClearLogsDesc),
    ),
    (
        Clear::All,
        Setting::noted("", Key::ClearAll, Key::ClearAllDesc),
    ),
];

const ALL: &[Setting] = &[
    crate::your_games::SHARE,
    crate::your_players::SHARE,
    DEVELOPER_MODE,
    SERVER_DISCOVERY,
    LAUNCH_AT_LOGIN,
    CLOSE_TO_TRAY,
    START_MINIMIZED,
    Setting::new("", Key::StorageHeading),
    CLEARS[0].1,
    CLEARS[1].1,
    CLEARS[2].1,
];

/// The page's rows, for the search. Where games and songs cannot be found there
/// is no row to share them.
pub const SETTINGS: &[Setting] = if SEES_GAMES { ALL } else { ALL.split_at(2).1 };

/// How long the clear button shows its result.
pub const RESULT_SHOWN: Duration = Duration::from_secs(2);

/// How long Clear & restart waits for the second click.
pub const CONFIRM_SHOWN: Duration = Duration::from_secs(3);

/// What a clear button removes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Clear {
    /// The kept pictures.
    Images,
    /// The log files.
    Logs,
    /// Both and most settings; the app starts again.
    All,
}

/// What a clear button shows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ClearState {
    /// Clear.
    #[default]
    Ready,
    /// Clear & restart was clicked once.
    Confirm,
    /// Files are being removed.
    Running,
    /// Every file went.
    Cleared,
    /// A file could not be removed.
    Failed,
}

/// Launch on login, as the system has it.
struct LoginRow {
    /// `None` until read, and where the system does not say: no row then.
    on: Option<bool>,
    /// The last change was refused.
    refused: bool,
    /// A change is under way: the system has not answered yet.
    changing: bool,
    /// The read or change under way. A newer one replaces it, so an answer
    /// that comes late cannot undo a click.
    work: Option<Task<()>>,
}

/// The Advanced page's state.
pub struct AdvancedState {
    login: LoginRow,
    /// The current client's servers, read each time the window opens.
    offer: Vec<ImportServer>,
    card: ImportCard,
    /// An import runs: its card waits.
    importing: bool,
    /// Each clear button, by [`Clear`].
    clear: [ClearState; 3],
    /// Replaced by the next read, so an older one cannot land after it.
    read: Option<Task<()>>,
    /// Show how each clear goes; the clears themselves finish without them.
    clearing: [Option<Task<()>>; 3],
}

impl AdvancedState {
    pub(crate) fn new(_cx: &App) -> Self {
        Self {
            login: LoginRow {
                on: None,
                refused: false,
                changing: false,
                work: None,
            },
            offer: Vec::new(),
            card: ImportCard::default(),
            importing: false,
            clear: [ClearState::default(); 3],
            read: None,
            clearing: [None, None, None],
        }
    }

    /// What the Launch on login row shows; `None` without the row.
    #[must_use]
    pub fn launch_at_login(&self) -> Option<bool> {
        self.login.on
    }

    /// The import card.
    #[must_use]
    pub fn card(&self) -> &ImportCard {
        &self.card
    }

    /// The button of `what`.
    #[must_use]
    pub fn clear(&self, what: Clear) -> ClearState {
        self.clear[what as usize]
    }

    /// Whether the search `query` finds the import on `tab`; only while
    /// there is something to import.
    #[must_use]
    pub fn matches(&self, tab: SettingsTab, query: &str) -> bool {
        tab == SettingsTab::Advanced
            && !self.offer.is_empty()
            && Text::new(Key::ImportLink)
                .resolve()
                .to_lowercase()
                .contains(&query.trim().to_lowercase())
    }
}

impl SettingsWindow {
    /// The Advanced page's state (tests).
    #[must_use]
    pub fn advanced(&self) -> &AdvancedState {
        &self.advanced
    }

    pub(crate) fn read_import_offer(&mut self, cx: &mut Context<Self>) {
        let read = self.actions.import_offer(cx);
        self.advanced.read = Some(cx.spawn(async move |this, cx| {
            let offer = read.await;
            this.update(cx, |this, cx| {
                this.advanced.offer = offer;
                cx.notify();
            })
            .ok();
        }));
    }

    pub(crate) fn read_launch_at_login(&mut self, cx: &mut Context<Self>) {
        if self.advanced.login.changing {
            return;
        }
        let read = self.actions.launch_at_login(cx);
        self.advanced.login.refused = false;
        self.advanced.login.work = Some(cx.spawn(async move |this, cx| {
            let on = read.await;
            this.update(cx, |this, cx| {
                this.advanced.login.on = on;
                cx.notify();
            })
            .ok();
        }));
    }

    /// The switch shows the pick at once and goes back when the system
    /// refuses it.
    fn set_launch_at_login(&mut self, on: bool, cx: &mut Context<Self>) {
        let login = &mut self.advanced.login;
        // One change at a time, so the last one to finish is the last pick.
        if login.on == Some(on) || login.changing {
            return;
        }
        login.on = Some(on);
        login.refused = false;
        login.changing = true;
        let change = self.actions.set_launch_at_login(on, cx);
        self.advanced.login.work = Some(cx.spawn(async move |this, cx| {
            let done = change.await;
            this.update(cx, |this, cx| {
                let login = &mut this.advanced.login;
                login.changing = false;
                if !done {
                    login.on = Some(!on);
                    login.refused = true;
                }
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    fn login_row(&self, _window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let login = &self.advanced.login;
        let set: SetSwitch<Self> = Rc::new(|this, on, cx| this.set_launch_at_login(on, cx));
        let name = "launch_at_login";
        let control = on_off(name, login.on?, true, set, cx);
        let note = if login.refused {
            Key::LaunchAtLoginFailed
        } else {
            Key::LaunchAtLoginDesc
        };
        let note = Some(Text::new(note).resolve());
        Some(row(Key::LaunchAtLogin, note, control, cx))
    }

    /// The row's button: the card with the servers found.
    pub fn open_import(&mut self, cx: &mut Context<Self>) {
        if !self.advanced.offer.is_empty() {
            self.advanced.card = ImportCard::Offer;
            cx.notify();
        }
    }

    /// Imports; the card's buttons wait, then it shows the result. The import
    /// goes on when the window closes.
    pub fn import_now(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.advanced.importing, true) {
            return;
        }
        let import = self.actions.import_now(cx);
        cx.spawn_in(window, async move |this, cx| {
            let done = import.await;
            this.update_in(cx, |this, window, cx| {
                // Closed meanwhile: the row is back and stays.
                if std::mem::take(&mut this.advanced.importing) {
                    this.advanced.card = done.map_or(ImportCard::Hidden, ImportCard::Done);
                }
                this.show_saved_values(window, cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// Not now, Done, or the window closed: the row is back.
    pub fn close_import(&mut self, cx: &mut Context<Self>) {
        self.advanced.card = ImportCard::Hidden;
        self.advanced.importing = false;
        cx.notify();
    }

    /// Clears `what`; a button runs one clear at a time. Clear & restart
    /// asks for a second click first.
    pub fn clear(&mut self, what: Clear, cx: &mut Context<Self>) {
        let slot = what as usize;
        match self.advanced.clear[slot] {
            ClearState::Ready if what == Clear::All => {
                self.advanced.clear[slot] = ClearState::Confirm;
                // The second click replaces this wait.
                self.advanced.clearing[slot] = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(CONFIRM_SHOWN).await;
                    this.update(cx, |this, cx| {
                        this.advanced.clear[slot] = ClearState::Ready;
                        cx.notify();
                    })
                    .ok();
                }));
                cx.notify();
                return;
            }
            ClearState::Ready | ClearState::Confirm => {}
            _ => return,
        }
        self.advanced.clear[slot] = ClearState::Running;
        let clear = match what {
            Clear::Images => self.actions.clear_image_cache(cx),
            Clear::Logs => self.actions.clear_logs(cx),
            Clear::All => self.actions.clear_all(cx),
        };
        self.advanced.clearing[slot] = Some(cx.spawn(async move |this, cx| {
            let state = if clear.await {
                ClearState::Cleared
            } else {
                ClearState::Failed
            };
            for (state, pause) in [(state, RESULT_SHOWN), (ClearState::Ready, Duration::ZERO)] {
                if this
                    .update(cx, |this, cx| {
                        this.advanced.clear[slot] = state;
                        cx.notify();
                    })
                    .is_err()
                {
                    return;
                }
                cx.background_executor().timer(pause).await;
            }
        }));
        cx.notify();
    }

    pub(crate) fn advanced_page(&self, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let switch = |setting: Setting, cx: &mut Context<Self>| {
            setting.row(self.switch(setting.key, window, cx), cx)
        };
        let rows: Vec<AnyElement> = [DEVELOPER_MODE, SERVER_DISCOVERY]
            .map(|setting| switch(setting, cx))
            .into_iter()
            .chain(self.login_row(window, cx))
            .chain([switch(CLOSE_TO_TRAY, cx), switch(START_MINIMIZED, cx)])
            .collect();
        let activity = self.activity_section(window, cx);
        std::iter::once(section(Key::AdvancedGeneral, rows, cx))
            .chain(activity)
            .chain(self.import_section(cx))
            .chain([self.storage_section(cx)])
            .collect()
    }

    fn import_section(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let me = cx.entity().downgrade();
        let close = {
            let me = me.clone();
            move |_: &mut Window, cx: &mut App| {
                me.update(cx, |v, cx| v.close_import(cx)).ok();
            }
        };
        let content = match &self.advanced.card {
            ImportCard::Hidden if self.advanced.offer.is_empty() => return None,
            ImportCard::Hidden => {
                let open = Button::new(
                    "settings-import",
                    ButtonKind::Secondary,
                    Text::new(Key::ImportOpen),
                )
                .on_click(move |_, cx| {
                    me.update(cx, |v, cx| v.open_import(cx)).ok();
                });
                row(
                    Key::ImportLink,
                    Some(Text::new(Key::ImportDesc).resolve()),
                    div()
                        .debug_selector(|| "settings-import".into())
                        .child(open),
                    cx,
                )
            }
            ImportCard::Offer => {
                let import = move |window: &mut Window, cx: &mut App| {
                    me.update(cx, |v, cx| v.import_now(window, cx)).ok();
                };
                import_card::offer(
                    &self.advanced.offer,
                    self.advanced.importing,
                    close,
                    import,
                    cx,
                )
            }
            ImportCard::Done(done) => import_card::done(done, close, cx),
        };
        let content = if self.advanced.card == ImportCard::Hidden {
            content
        } else {
            div()
                .max_w(px(420.))
                .pt(px(8.))
                .child(content)
                .into_any_element()
        };
        Some(section(Key::ImportHeading, [content], cx))
    }

    fn storage_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let rows = CLEARS.map(|(what, setting)| setting.row(self.clear_button(what, cx), cx));
        section(Key::StorageHeading, rows, cx)
    }

    fn clear_button(&self, what: Clear, cx: &mut Context<Self>) -> AnyElement {
        let me = cx.entity().downgrade();
        let state = self.advanced.clear(what);
        let label = match state {
            ClearState::Ready if what == Clear::All => Key::CacheClearRestart,
            ClearState::Ready => Key::CacheClear,
            ClearState::Confirm => Key::CacheClearConfirm,
            ClearState::Running => Key::CacheClearing,
            ClearState::Cleared => Key::CacheCleared,
            ClearState::Failed => Key::CacheClearFailed,
        };
        let kind = if state == ClearState::Confirm {
            ButtonKind::Danger
        } else {
            ButtonKind::Secondary
        };
        let id = match what {
            Clear::Images => "settings-clear-images",
            Clear::Logs => "settings-clear-logs",
            Clear::All => "settings-clear-all",
        };
        let button = Button::new(id, kind, Text::new(label))
            .disabled(!matches!(state, ClearState::Ready | ClearState::Confirm))
            .on_click(move |_, cx| {
                me.update(cx, |v, cx| v.clear(what, cx)).ok();
            });
        div()
            .debug_selector(move || id.into())
            .child(button)
            .into_any_element()
    }
}
