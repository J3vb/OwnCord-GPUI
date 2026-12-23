//! The user's own themes (UI-126): the store, what the theme in use draws
//! with, the 15 seconds a new one has to be kept, and theme files. Rules as
//! the current client's (J3vb/OwnCord
//! `Client/src/features/custom-themes/customThemeKeepPrompt.ts` and
//! `customThemeSection.ts`).

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use std::time::Duration;

use gpui::{App, AppContext as _, Context, Entity, Global, PathPromptOptions, Task};
use owncord_bridge::{Tokio, spawn_tokio};
use owncord_client::downloads::downloads_dir;
use owncord_client::downloads::save_bytes;
use owncord_client::themes::{
    MAX_THEME_FILE_CHARS, MAX_THEMES, SavedTheme, ThemeError, ThemeStore, file_name, read_file,
    to_css,
};
use owncord_ui::theme::{Colors, OWN_THEME, to_hex};
use owncord_ui::{Key, Text, Theme, ThemeTokens, Toast, ToastKind, parse_hex};

/// How long a theme just switched on waits for "Keep theme".
pub const KEEP_SECONDS: u32 = 15;

/// The user's own themes, for every window.
pub struct ThemeDesk {
    store: Arc<ThemeStore>,
    /// Seconds until the theme on trial goes away again.
    left: Option<u32>,
    clock: Task<()>,
    _changes: Task<()>,
}

struct GlobalDesk(Entity<ThemeDesk>);

impl Global for GlobalDesk {}

/// Starts the themes of `store`.
pub fn init_themes(store: Arc<ThemeStore>, cx: &mut App) {
    let desk = cx.new(|cx: &mut Context<ThemeDesk>| {
        let mut changes = store.subscribe();
        let follow = cx.spawn(async move |this, cx| {
            while changes.changed().await.is_ok() {
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    return;
                }
            }
        });
        ThemeDesk {
            store,
            left: None,
            clock: Task::ready(()),
            _changes: follow,
        }
    });
    cx.set_global(GlobalDesk(desk));
}

/// What `theme` draws with.
#[must_use]
pub fn tokens(theme: &SavedTheme) -> ThemeTokens {
    ThemeTokens::own(&theme.base, |name| parse_hex(theme.colors.get(name)?))
}

/// The built-in theme a new one starts from: the one on screen, or the one
/// under the user's own theme.
#[must_use]
pub fn base_now(cx: &App) -> String {
    let name = Theme::of(cx).name;
    let own = ThemeDesk::get(cx)
        .filter(|_| name == OWN_THEME)
        .and_then(|d| d.read(cx).store.active());
    own.map_or_else(|| name.to_owned(), |theme| theme.base)
}

/// `theme` as a file: every colour it draws with, so it looks the same over
/// any built-in theme.
#[must_use]
pub fn css(theme: &SavedTheme) -> String {
    let colors = tokens(theme).colors;
    let hex: Vec<(&str, String)> = Colors::NAMES
        .iter()
        .filter_map(|name| Some((*name, to_hex(colors.named(name)?))))
        .collect();
    to_css(&theme.name, hex.iter().map(|(name, v)| (*name, v.as_str())))
}

/// Why a theme was not saved or imported, for the user.
#[must_use]
pub fn problem(why: ThemeError) -> Text {
    match why {
        ThemeError::NoName => Text::new(Key::ThemeNoName),
        ThemeError::Full => Text::new(Key::ThemesFull).arg("limit", MAX_THEMES.to_string()),
        ThemeError::Gone => Text::new(Key::ThemeGone),
        ThemeError::TooBig => {
            Text::new(Key::ThemeTooBig).arg("limit", MAX_THEME_FILE_CHARS.to_string())
        }
        ThemeError::Unreadable => Text::new(Key::ThemeUnreadable),
        ThemeError::NoColors => Text::new(Key::ThemeNoColors),
    }
}

fn fail(text: Text, cx: &mut App) {
    Toast::new(ToastKind::Error, text).show(cx);
}

impl ThemeDesk {
    /// The desk, once the app started it.
    pub fn get(cx: &App) -> Option<Entity<Self>> {
        cx.try_global::<GlobalDesk>().map(|d| d.0.clone())
    }

    /// The saved themes.
    #[must_use]
    pub fn store(&self) -> &Arc<ThemeStore> {
        &self.store
    }

    /// Seconds left to keep the theme on trial.
    #[must_use]
    pub fn left(&self) -> Option<u32> {
        self.left
    }

    /// Switches `id` on; it goes away again unless the user keeps it.
    pub fn start(&mut self, id: &str, cx: &mut Context<Self>) {
        if !self.store.start(id) {
            fail(problem(ThemeError::Gone), cx);
            return;
        }
        self.left = Some(KEEP_SECONDS);
        self.clock = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let going = this.update(cx, |this, cx| this.tick(cx));
                if !going.unwrap_or(false) {
                    return;
                }
            }
        });
        cx.notify();
    }

    /// One second less; `false` once the trial is over.
    fn tick(&mut self, cx: &mut Context<Self>) -> bool {
        let left = self.left.unwrap_or(0).saturating_sub(1);
        if left > 0 && self.store.on_trial() {
            self.left = Some(left);
            cx.notify();
            return true;
        }
        self.left = None;
        self.store.go_back();
        cx.notify();
        false
    }

    /// The user keeps the theme on trial.
    pub fn keep(&mut self, cx: &mut Context<Self>) {
        self.store.keep();
        self.ended(cx);
    }

    /// Back to the theme before the trial.
    pub fn go_back(&mut self, cx: &mut Context<Self>) {
        self.store.go_back();
        self.ended(cx);
    }

    /// Back to the built-in theme.
    pub fn turn_off(&mut self, cx: &mut Context<Self>) {
        self.store.turn_off();
        self.ended(cx);
    }

    /// Deletes the theme `id`.
    pub fn delete(&mut self, id: &str, cx: &mut Context<Self>) {
        self.store.delete(id);
        if !self.store.on_trial() {
            self.ended(cx);
        }
    }

    fn ended(&mut self, cx: &mut Context<Self>) {
        self.left = None;
        self.clock = Task::ready(());
        cx.notify();
    }

    /// Asks for a theme file and adds it to the list.
    pub fn import(cx: &mut App) {
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: None,
        });
        cx.spawn(async move |cx| {
            let path = match chosen.await {
                Ok(Ok(Some(paths))) => paths.into_iter().next(),
                Ok(Err(_)) => {
                    cx.update(|cx| fail(Text::new(Key::AttachUnavailable), cx));
                    None
                }
                Ok(Ok(None)) | Err(_) => None,
            };
            let Some(path) = path else {
                return;
            };
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let read = cx
                .background_executor()
                .spawn(async move { read_file(&path) });
            let css = read.await;
            cx.update(|cx| {
                let Some(desk) = Self::get(cx) else {
                    return;
                };
                let store = Arc::clone(&desk.read(cx).store);
                let unnamed = Text::new(Key::ThemeUntitled).resolve();
                let base = base_now(cx);
                match css.and_then(|css| store.import(&name, &css, &base, &unnamed)) {
                    Ok(name) => {
                        let done = Text::new(Key::ThemeImported).arg("name", name);
                        Toast::new(ToastKind::Success, done).show(cx);
                    }
                    Err(why) => fail(problem(why), cx),
                }
            });
        })
        .detach();
    }

    /// Asks where to save `theme` as a file, then writes it there.
    pub fn export(theme: &SavedTheme, cx: &mut App) {
        let bytes = Arc::new(css(theme).into_bytes());
        let chosen = cx.prompt_for_new_path(&downloads_dir(), Some(&file_name(&theme.name)));
        cx.spawn(async move |cx| match chosen.await {
            Ok(Ok(Some(dest))) => {
                let saved = cx.update(|cx| write(bytes, dest, cx)).await;
                if !saved {
                    cx.update(|cx| fail(Text::new(Key::ThemeExportFailed), cx));
                }
            }
            Ok(Err(_)) => cx.update(|cx| fail(Text::new(Key::SaveUnavailable), cx)),
            Ok(Ok(None)) | Err(_) => {}
        })
        .detach();
    }
}

/// Writes `bytes` to `dest` on the client's runtime.
fn write(bytes: Arc<Vec<u8>>, dest: PathBuf, cx: &mut App) -> Task<bool> {
    if !cx.has_global::<Tokio>() {
        return Task::ready(false);
    }
    let job = save_bytes(bytes, dest, Arc::new(AtomicU64::new(0)));
    let task = spawn_tokio(cx, job);
    cx.spawn(async move |_| matches!(task.await, Ok(Ok(_))))
}
