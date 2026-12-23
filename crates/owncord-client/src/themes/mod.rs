//! The user's own themes (UI-126): a list of named palettes, at most one in
//! use. A theme just switched on is a trial until the user keeps it; the one
//! to go back to is saved with it, so a start before that goes back too.
//!
//! Ported from J3vb/OwnCord (AGPL-3.0):
//! `Client/src/features/custom-themes/customTheme.ts` (limits, trial, file
//! names) and `customThemeSection.ts` (import and export). A theme here is a
//! set of colours, not CSS that is run (D-352).

mod css;
mod pictures;

use std::fmt;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use tokio::sync::watch;

pub use pictures::{MAX_PICTURE_MB, PictureError, ThemePictures};

pub use owncord_persist::{
    MAX_THEME_NAME_CHARS, MAX_THEMES, SavedTheme, ThemePicture, ThemePictureDir, ThemeTrial,
    ThemesFile,
};

/// Longest theme file read, in characters.
pub const MAX_THEME_FILE_CHARS: usize = 100_000;

/// Every colour a theme can set, as the current client's CSS custom
/// properties name them without the leading `--`.
pub const THEME_COLORS: &[&str] = &[
    "bg-primary",
    "bg-secondary",
    "bg-tertiary",
    "bg-input",
    "bg-hover",
    "bg-active",
    "bg-overlay",
    "bg-modifier-hover",
    "bg-modifier-active",
    "bg-modifier-selected",
    "border",
    "border-strong",
    "border-control",
    "text-normal",
    "text-muted",
    "text-faint",
    "text-micro",
    "header-primary",
    "header-secondary",
    "channel-icon",
    "text-link",
    "interactive-normal",
    "interactive-hover",
    "interactive-active",
    "interactive-muted",
    "accent",
    "accent-hover",
    "accent-active",
    "on-accent",
    "accent-text",
    "focus-ring",
    "green",
    "yellow",
    "red",
    "success-fill",
    "danger-fill",
    "danger-fill-hover",
    "text-positive",
    "text-warning",
    "text-danger",
    "scrollbar-thin-thumb",
];

/// Why a theme was not saved or imported.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ThemeError {
    /// It has no name.
    #[error("a theme needs a name")]
    NoName,
    /// There are [`MAX_THEMES`] already.
    #[error("too many themes")]
    Full,
    /// It was deleted meanwhile.
    #[error("the theme is gone")]
    Gone,
    /// The file is longer than [`MAX_THEME_FILE_CHARS`].
    #[error("the theme file is too big")]
    TooBig,
    /// The file could not be read, or is not text.
    #[error("the theme file could not be read")]
    Unreadable,
    /// The file holds no colour this app draws with.
    #[error("no colours in the theme file")]
    NoColors,
}

/// Receives every change as the whole document, to queue a disk write.
/// Called with the store's lock held; it must not block or call back into
/// the store.
pub trait ThemesSink: Send + Sync + 'static {
    /// The themes changed.
    fn themes_changed(&self, file: &ThemesFile);
}

/// The themes, and which one is on.
pub struct ThemeStore {
    file: Mutex<ThemesFile>,
    changed: watch::Sender<()>,
    sink: Option<Arc<dyn ThemesSink>>,
    pictures: Option<ThemePictures>,
}

impl fmt::Debug for ThemeStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ThemeStore")
            .field("themes", &self.read().themes.len())
            .field("saved", &self.sink.is_some())
            .finish()
    }
}

impl Default for ThemeStore {
    fn default() -> Self {
        Self::new(ThemesFile::default(), None)
    }
}

impl ThemeStore {
    /// The themes in `file`, saved through `sink`. A trial the last run left
    /// goes back to what was there before it.
    #[must_use]
    pub fn new(file: ThemesFile, sink: Option<Arc<dyn ThemesSink>>) -> Self {
        let this = Self {
            file: Mutex::new(file),
            changed: watch::Sender::new(()),
            sink,
            pictures: None,
        };
        this.go_back();
        this
    }

    fn read(&self) -> MutexGuard<'_, ThemesFile> {
        self.file.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn change<R>(&self, f: impl FnOnce(&mut ThemesFile) -> R) -> R {
        let mut file = self.read();
        let before = file.clone();
        let out = f(&mut file);
        if *file != before {
            if let Some(sink) = &self.sink {
                sink.themes_changed(&file);
            }
            self.changed.send_replace(());
        }
        out
    }

    /// Hears of every change.
    #[must_use]
    pub fn subscribe(&self) -> watch::Receiver<()> {
        self.changed.subscribe()
    }

    /// The store with its background pictures in `pictures`.
    #[must_use]
    pub fn with_pictures(mut self, pictures: ThemePictures) -> Self {
        self.pictures = Some(pictures);
        self
    }

    /// The background pictures; `None` when nothing is saved this run.
    #[must_use]
    pub fn pictures(&self) -> Option<&ThemePictures> {
        self.pictures.as_ref()
    }

    /// The themes, oldest first.
    #[must_use]
    pub fn list(&self) -> Vec<SavedTheme> {
        self.read().themes.clone()
    }

    /// The theme in use, if it is one of the user's own.
    #[must_use]
    pub fn active(&self) -> Option<SavedTheme> {
        let file = self.read();
        let id = file.active.as_deref()?;
        file.themes.iter().find(|t| t.id == id).cloned()
    }

    /// Whether the theme in use still waits for the user to keep it.
    #[must_use]
    pub fn on_trial(&self) -> bool {
        self.read().trial.is_some()
    }

    /// Switches `id` on, as a trial. One that runs already keeps what it
    /// goes back to. `false` when the theme is gone.
    pub fn start(&self, id: &str) -> bool {
        self.change(|f| {
            if !f.themes.iter().any(|t| t.id == id) {
                return false;
            }
            let previous = f.active.replace(id.to_owned());
            f.trial.get_or_insert(ThemeTrial { previous });
            true
        })
    }

    /// The user keeps the theme in use.
    pub fn keep(&self) {
        self.change(|f| f.trial = None);
    }

    /// Ends a trial with the theme it started from.
    pub fn go_back(&self) {
        self.change(|f| {
            if let Some(trial) = f.trial.take() {
                f.active = trial
                    .previous
                    .filter(|id| f.themes.iter().any(|t| t.id == *id));
            }
        });
    }

    /// Back to the built-in theme, for good.
    pub fn turn_off(&self) {
        self.change(|f| {
            f.active = None;
            f.trial = None;
        });
    }

    /// Saves `theme`: the one with its id is replaced, one without an id is
    /// new. Answers its id.
    ///
    /// # Errors
    ///
    /// [`ThemeError::NoName`], [`ThemeError::Full`] and
    /// [`ThemeError::Gone`].
    pub fn save(&self, mut theme: SavedTheme) -> Result<String, ThemeError> {
        theme.name = clean_name(&theme.name);
        if theme.name.is_empty() {
            return Err(ThemeError::NoName);
        }
        self.change(|f| {
            if theme.id.is_empty() {
                if f.themes.len() >= MAX_THEMES {
                    return Err(ThemeError::Full);
                }
                theme.id = uuid::Uuid::new_v4().to_string();
                let id = theme.id.clone();
                f.themes.push(theme);
                return Ok(id);
            }
            let old = f.themes.iter_mut().find(|t| t.id == theme.id);
            let old = old.ok_or(ThemeError::Gone)?;
            *old = theme;
            Ok(old.id.clone())
        })
    }

    /// Deletes `id`; the built-in theme is back when it was in use.
    pub fn delete(&self, id: &str) {
        self.change(|f| {
            f.themes.retain(|t| t.id != id);
            if f.active.as_deref() == Some(id) {
                f.active = None;
                f.trial = None;
            }
        });
    }

    /// Adds the theme file `file_name` with the text `css`, over the
    /// built-in theme `base`. Answers the theme's name; empty when the file
    /// has none.
    ///
    /// # Errors
    ///
    /// [`ThemeError::TooBig`], [`ThemeError::NoColors`] and
    /// [`ThemeError::Full`].
    pub fn import(
        &self,
        file_name: &str,
        css: &str,
        base: &str,
        unnamed: &str,
    ) -> Result<String, ThemeError> {
        if css.chars().count() > MAX_THEME_FILE_CHARS {
            return Err(ThemeError::TooBig);
        }
        let colors = css::read(css);
        if colors.is_empty() {
            return Err(ThemeError::NoColors);
        }
        let stem = match file_name
            .len()
            .checked_sub(4)
            .map(|at| file_name.split_at_checked(at))
        {
            Some(Some((stem, end))) if end.eq_ignore_ascii_case(".css") => stem,
            _ => file_name,
        };
        let mut name = clean_name(stem);
        if name.is_empty() {
            unnamed.clone_into(&mut name);
        }
        self.save(SavedTheme {
            name: name.clone(),
            base: base.to_owned(),
            colors,
            ..SavedTheme::default()
        })?;
        Ok(name)
    }

    /// Adds the themes of `from` that are not here yet, as many as fit;
    /// returns how many. With `switch_on` the one in use there is on here
    /// too, unless one of the user's own is on already.
    pub fn take(&self, from: &ThemesFile, switch_on: bool) -> usize {
        self.change(|f| {
            let mut taken = 0;
            for theme in &from.themes {
                if f.themes.len() < MAX_THEMES && !f.themes.iter().any(|t| t.id == theme.id) {
                    f.themes.push(theme.clone());
                    taken += 1;
                    if switch_on && f.active.is_none() && from.active.as_ref() == Some(&theme.id) {
                        f.active.clone_from(&from.active);
                    }
                }
            }
            taken
        })
    }
}

/// The current client's list of themes, a JSON list, and the id of the one
/// in use, over the built-in theme `base`. A theme that sets no colour this
/// app draws with is left out, and pictures stay behind.
#[must_use]
pub(crate) fn from_current_client(
    list: Option<&str>,
    active: Option<&str>,
    base: &str,
) -> ThemesFile {
    let entries: Vec<serde_json::Value> = list
        .and_then(|list| serde_json::from_str(list).ok())
        .unwrap_or_default();
    let mut themes: Vec<SavedTheme> = Vec::new();
    for entry in &entries {
        let part = |name: &str| entry.get(name).and_then(serde_json::Value::as_str);
        let (Some(id), Some(name), Some(css)) = (part("id"), part("name"), part("css")) else {
            continue;
        };
        let name = clean_name(name);
        if !owncord_persist::valid_theme_id(id)
            || themes.iter().any(|t| t.id == id)
            || name.is_empty()
            || css.chars().count() > MAX_THEME_FILE_CHARS
        {
            continue;
        }
        let colors = css::read(css);
        if colors.is_empty() {
            continue;
        }
        themes.push(SavedTheme {
            id: id.to_owned(),
            name,
            base: base.to_owned(),
            colors,
            ..SavedTheme::default()
        });
        if themes.len() == MAX_THEMES {
            break;
        }
    }
    let active = active
        .filter(|id| themes.iter().any(|t| t.id == *id))
        .map(str::to_owned);
    ThemesFile {
        themes,
        active,
        trial: None,
    }
}

/// The text of the theme file at `path`. Blocks on the disk.
///
/// # Errors
///
/// [`ThemeError::TooBig`] and [`ThemeError::Unreadable`].
pub fn read_file(path: &Path) -> Result<String, ThemeError> {
    // A character takes at most four bytes.
    let most = u64::try_from(MAX_THEME_FILE_CHARS * 4).unwrap_or(u64::MAX);
    let bytes = match owncord_persist::read_capped(path, most) {
        Ok(Some(bytes)) => bytes,
        Err(owncord_persist::PersistError::TooLarge { .. }) => return Err(ThemeError::TooBig),
        Ok(None) | Err(_) => return Err(ThemeError::Unreadable),
    };
    let text = String::from_utf8(bytes).map_err(|_| ThemeError::Unreadable)?;
    Ok(text
        .strip_prefix('\u{feff}')
        .map_or(text.clone(), str::to_owned))
}

/// `name` without control characters and outer spaces, cut to the limit.
fn clean_name(name: &str) -> String {
    let shown: String = name.chars().filter(|c| !c.is_control()).collect();
    let cut: String = shown.trim().chars().take(MAX_THEME_NAME_CHARS).collect();
    cut.trim_end().to_owned()
}

/// The file name to save the theme `name` under: lowercase letters, digits
/// and dashes.
#[must_use]
pub fn file_name(name: &str) -> String {
    let mut slug = String::new();
    for c in name.to_lowercase().chars() {
        if c.is_ascii_alphanumeric() {
            slug.push(c);
        } else if !slug.is_empty() && !slug.ends_with('-') {
            slug.push('-');
        }
    }
    let slug = slug.trim_end_matches('-');
    format!("{}.css", if slug.is_empty() { "theme" } else { slug })
}

/// A theme as a file: `colors` are the ones it is drawn with, by name.
#[must_use]
pub fn to_css<'a>(name: &str, colors: impl Iterator<Item = (&'a str, &'a str)>) -> String {
    css::write(name, colors)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(name: &str) -> SavedTheme {
        SavedTheme {
            name: name.into(),
            base: "midnight".into(),
            ..SavedTheme::default()
        }
    }

    #[derive(Default)]
    struct Saved(Mutex<Vec<ThemesFile>>);

    impl ThemesSink for Saved {
        fn themes_changed(&self, file: &ThemesFile) {
            self.0.lock().unwrap().push(file.clone());
        }
    }

    /// Edge case: the app stops (or is killed) before the user kept a theme.
    #[test]
    fn a_theme_not_kept_is_off_again_after_a_restart() {
        let saved = Arc::new(Saved::default());
        let store = ThemeStore::new(ThemesFile::default(), Some(Arc::clone(&saved) as _));
        let first = store.save(named("One")).unwrap();
        let second = store.save(named("Two")).unwrap();
        assert!(store.start(&first));
        store.keep();
        assert!(store.start(&second) && store.on_trial());
        let on_disk = saved.0.lock().unwrap().last().unwrap().clone();
        assert_eq!(on_disk.active, Some(second.clone()), "saved with its trial");
        let next = ThemeStore::new(on_disk, None);
        assert_eq!(next.active().unwrap().id, first);
        assert!(!next.on_trial());
        // Trying a third while the second is on trial still goes back to
        // the one that was kept.
        assert!(store.start(&first) && store.start(&second));
        store.go_back();
        assert_eq!(store.active().unwrap().id, first);
        store.go_back();
        assert_eq!(store.active().unwrap().id, first, "no trial, no change");
    }

    #[test]
    fn deleting_or_turning_off_the_theme_in_use_ends_its_trial() {
        let store = ThemeStore::default();
        let id = store.save(named("One")).unwrap();
        store.start(&id);
        store.delete(&id);
        assert!(store.active().is_none() && !store.on_trial());
        assert!(!store.start(&id), "gone");
        let gone = SavedTheme { id, ..named("One") };
        assert_eq!(store.save(gone), Err(ThemeError::Gone));
        // The one to go back to is deleted during a trial.
        let a = store.save(named("A")).unwrap();
        let b = store.save(named("B")).unwrap();
        store.start(&a);
        store.keep();
        store.start(&b);
        store.delete(&a);
        store.go_back();
        assert!(store.active().is_none());
        store.start(&b);
        store.turn_off();
        assert!(store.active().is_none() && !store.on_trial());
    }

    #[test]
    fn names_are_cleaned_and_the_list_is_limited() {
        let store = ThemeStore::default();
        assert_eq!(store.save(named(" \n ")), Err(ThemeError::NoName));
        store
            .save(named(&format!(" a\u{7}b{}", "c".repeat(60))))
            .unwrap();
        let name = store.list()[0].name.clone();
        assert_eq!(name.chars().count(), MAX_THEME_NAME_CHARS);
        assert!(name.starts_with("abc"));
        for _ in 1..MAX_THEMES {
            store.save(named("x")).unwrap();
        }
        assert_eq!(store.save(named("x")), Err(ThemeError::Full));
        let mut last = store.list().pop().unwrap();
        last.name = "y".into();
        assert!(store.save(last).is_ok(), "an edit still fits");
    }

    #[test]
    fn a_file_is_imported_under_its_name() {
        let store = ThemeStore::default();
        let import = |name: &str, css: &str| store.import(name, css, "dark", "Untitled theme");
        let css = ":root { --accent: #fff }";
        assert_eq!(import("Evening plum.CSS", css).unwrap(), "Evening plum");
        assert_eq!(import(".css", css).unwrap(), "Untitled theme");
        assert_eq!(import("é.css", css).unwrap(), "é");
        assert_eq!(store.list()[0].colors["accent"], "#ffffff");
        assert_eq!(store.list()[0].base, "dark");
        let empty = import("a.css", ".a { color: red }");
        assert_eq!(empty, Err(ThemeError::NoColors));
        let long = " ".repeat(MAX_THEME_FILE_CHARS + 1);
        assert_eq!(import("a.css", &long), Err(ThemeError::TooBig));
    }

    #[test]
    fn a_theme_is_saved_under_a_plain_file_name() {
        assert_eq!(file_name("Evening Plum!"), "evening-plum.css");
        assert_eq!(file_name("../..\\x"), "x.css");
        assert_eq!(file_name("été"), "t.css");
        assert_eq!(file_name("日本"), "theme.css");
    }
}
