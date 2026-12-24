//! Account > Profile (UI-16): display name, about me and banner colour,
//! with a preview card and one Save profile button. The fields start from
//! the signed-in user's member row; Save sends only what changed.

use owncord_client::profile_input::{
    AboutError, DisplayNameError, MAX_ABOUT_CHARS, MAX_DISPLAY_NAME_CHARS, check_about,
    check_display_name,
};
use owncord_client::types::{SessionId, UserId};
use owncord_client::{ProfileChanges, ProfileEditError};
use owncord_ui::color_field::ColorField;
use owncord_ui::{ComposerEditor, Key, Text, TextField};

/// Banner colours offered as swatches (UI-16).
pub const BANNER_SWATCHES: &[&str] = &["#2f6f8f", "#c0506f", "#3f8f4f", "#6c5fc7", "#c77d2a"];

/// What the server has for the profile, as the fields show it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProfileValues {
    /// The display name; empty falls back to the username.
    pub display_name: String,
    /// About me.
    pub about: String,
    /// Banner colour, lower case; `None` for no colour.
    pub banner_color: Option<String>,
}

impl ProfileValues {
    /// The values as the server would store them (spaces collapsed and
    /// trimmed, colour lower case, an empty colour as none); a field that
    /// fails its check stays as typed.
    #[must_use]
    pub fn normalized(&self) -> Self {
        Self {
            display_name: check_display_name(&self.display_name)
                .unwrap_or_else(|_| self.display_name.clone()),
            about: check_about(&self.about).unwrap_or_else(|_| self.about.clone()),
            banner_color: self
                .banner_color
                .as_deref()
                .map(str::trim)
                .filter(|c| !c.is_empty())
                .map(str::to_lowercase),
        }
    }
}

/// Edits left unsaved when the settings window went away without being
/// left, as when it goes to the tray. They live as long as the app.
struct Draft {
    who: (SessionId, UserId),
    saved: ProfileValues,
    edited: ProfileValues,
}

impl gpui::Global for Draft {}

/// Where a save stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SaveState {
    /// Nothing to report.
    Idle,
    /// The request is out.
    Saving,
    /// The server took it.
    Saved,
    /// It failed; the text says why.
    Failed(Key),
}

/// The editor's state.
pub struct ProfileEditor {
    /// Display name field.
    pub name: TextField,
    /// About me field.
    pub about: ComposerEditor,
    /// The banner colour as edited.
    pub banner_color: Option<String>,
    /// The banner colour as text and sliders.
    pub banner_field: ColorField,
    /// What the server has.
    pub saved: ProfileValues,
    /// The session and user the fields were filled for.
    pub loaded_for: Option<(SessionId, UserId)>,
    /// The last save.
    pub state: SaveState,
}

impl ProfileEditor {
    /// Empty fields; [`Self::load`] fills them.
    pub fn new(window: &mut gpui::Window, cx: &mut gpui::App) -> Self {
        Self {
            name: TextField::new(
                Text::new(Key::ProfileDisplayNamePlaceholder),
                false,
                window,
                cx,
            ),
            about: ComposerEditor::area(Text::new(Key::ProfileAboutPlaceholder), 3, 6, window, cx),
            banner_color: None,
            banner_field: ColorField::new(Text::new(Key::ProfileBannerNone), window, cx),
            saved: ProfileValues::default(),
            loaded_for: None,
            state: SaveState::Idle,
        }
    }

    /// The values as edited.
    pub fn current(&self, cx: &gpui::App) -> ProfileValues {
        ProfileValues {
            display_name: self.name.value(cx).to_string(),
            about: self.about.value(cx).to_string(),
            banner_color: self.banner_color.clone(),
        }
    }

    /// Whether anything differs from what the server has.
    pub fn dirty(&self, cx: &gpui::App) -> bool {
        self.loaded_for.is_some() && self.current(cx).normalized() != self.saved
    }

    /// Fills the fields with `values` for `who`.
    pub fn load(
        &mut self,
        who: (SessionId, UserId),
        values: ProfileValues,
        window: &mut gpui::Window,
        cx: &mut gpui::App,
    ) {
        self.name.set_value(values.display_name.clone(), window, cx);
        self.about.set_value(values.about.clone(), window, cx);
        self.show_banner(values.banner_color.clone(), window, cx);
        self.saved = values.normalized();
        self.loaded_for = Some(who);
        self.state = SaveState::Idle;
    }

    /// Makes `color` the banner colour being edited (`None`: no colour).
    pub fn show_banner(
        &mut self,
        color: Option<String>,
        window: &mut gpui::Window,
        cx: &mut gpui::App,
    ) {
        let shown = color.as_deref().unwrap_or_default();
        self.banner_field.set_value(shown, window, cx);
        self.banner_color = color;
    }

    /// A field changed: a past result no longer applies. A save that is
    /// out stays out, so Save stays off until it answers.
    pub fn edited(&mut self) {
        if self.state != SaveState::Saving {
            self.state = SaveState::Idle;
        }
    }

    /// The server's copy changed while edits are open: each field the
    /// user has not touched takes the new value, edited ones keep theirs,
    /// and `values` becomes the baseline.
    pub fn rebase(&mut self, values: ProfileValues, window: &mut gpui::Window, cx: &mut gpui::App) {
        let cur = self.current(cx).normalized();
        if cur.display_name == self.saved.display_name {
            self.name.set_value(values.display_name.clone(), window, cx);
        }
        if cur.about == self.saved.about {
            self.about.set_value(values.about.clone(), window, cx);
        }
        if cur.banner_color == self.saved.banner_color {
            self.show_banner(values.banner_color.clone(), window, cx);
        }
        self.saved = values;
    }

    /// Keeps unsaved edits for the next window.
    pub(crate) fn keep_draft(&self, cx: &mut gpui::App) {
        if let Some(who) = self.loaded_for.filter(|_| self.dirty(cx)) {
            let draft = Draft {
                who,
                saved: self.saved.clone(),
                edited: self.current(cx),
            };
            cx.set_global(draft);
        }
    }

    /// Puts back the edits kept for `who`, on the values they were made on.
    pub(crate) fn take_draft(
        &mut self,
        who: (SessionId, UserId),
        window: &mut gpui::Window,
        cx: &mut gpui::App,
    ) {
        if !cx.try_global::<Draft>().is_some_and(|d| d.who == who) {
            return;
        }
        let draft = cx.remove_global::<Draft>();
        self.load(who, draft.edited, window, cx);
        self.saved = draft.saved;
    }

    /// Puts the fields back to what the server has.
    pub fn discard(&mut self, window: &mut gpui::Window, cx: &mut gpui::App) {
        if let Some(who) = self.loaded_for {
            self.load(who, self.saved.clone(), window, cx);
        }
    }

    /// The field problem to show under the fields, checked as the user
    /// types; `None` when both are fine. What the server already has is not
    /// sent, so it is not checked either.
    pub fn field_problem(&self, cx: &gpui::App) -> Option<Key> {
        let v = self.current(cx);
        if v.display_name != self.saved.display_name
            && let Err(e) = check_display_name(&v.display_name)
        {
            return Some(name_problem(e));
        }
        if v.about == self.saved.about {
            return None;
        }
        check_about(&v.about)
            .err()
            .map(|_: AboutError| Key::ProfileAboutTooLong)
    }

    /// The changes to send: only fields that differ from the server's.
    pub fn changes(&self, cx: &gpui::App) -> ProfileChanges {
        let v = self.current(cx).normalized();
        let mut changes = ProfileChanges::default();
        if v.display_name != self.saved.display_name {
            changes.display_name = Some(v.display_name);
        }
        if v.about != self.saved.about {
            changes.about = Some(v.about);
        }
        if v.banner_color != self.saved.banner_color {
            changes.banner_color = Some(v.banner_color.unwrap_or_default());
        }
        changes
    }
}

/// The counter beside a label: `count` characters used of `max`.
pub fn counter(count: usize, max: usize) -> Text {
    Text::new(Key::ProfileCounter)
        .arg("count", count.to_string())
        .arg("max", max.to_string())
}

/// The display name counter, counted as the check counts: runs of spaces
/// as one, ends trimmed.
pub fn name_counter(text: &str) -> Text {
    let words: usize = text.split_whitespace().map(|w| w.chars().count() + 1).sum();
    counter(words.saturating_sub(1), MAX_DISPLAY_NAME_CHARS)
}

/// The about counter, counted as the check counts: ends trimmed.
pub fn about_counter(text: &str) -> Text {
    counter(text.trim().chars().count(), MAX_ABOUT_CHARS)
}

fn name_problem(e: DisplayNameError) -> Key {
    match e {
        DisplayNameError::TooLong => Key::ProfileNameTooLong,
        _ => Key::ProfileNameBadChars,
    }
}

/// The line shown after a failed save.
pub fn save_problem(e: &ProfileEditError) -> Key {
    match e {
        ProfileEditError::Invalid(fields) => match (fields.display_name, fields.about) {
            (Some(e), _) => name_problem(e),
            (None, Some(_)) => Key::ProfileAboutTooLong,
            (None, None) => Key::ProfileSaveFailed,
        },
        ProfileEditError::TimedOut => Key::ProfileTimedOut,
        ProfileEditError::RateLimited => Key::ProfileRateLimited,
        ProfileEditError::Rejected => Key::ProfileRejected,
        ProfileEditError::Unavailable | ProfileEditError::Client(_) => Key::ProfileUnavailable,
        _ => Key::ProfileSaveFailed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_save_fault_names_its_reason() {
        assert_eq!(
            save_problem(&ProfileEditError::TimedOut),
            Key::ProfileTimedOut
        );
        assert_eq!(
            save_problem(&ProfileEditError::RateLimited),
            Key::ProfileRateLimited
        );
        assert_eq!(
            save_problem(&ProfileEditError::Failed),
            Key::ProfileSaveFailed
        );
    }

    #[test]
    fn the_counter_counts_characters() {
        assert_eq!(name_counter("Zoë").resolve(), "3 / 32");
        assert_eq!(about_counter("").resolve(), "0 / 300");
        assert_eq!(name_counter(" Ann  Lee ").resolve(), "7 / 32");
        assert_eq!(about_counter("  hi \n").resolve(), "2 / 300");
    }

    #[test]
    fn values_compare_as_the_server_stores_them() {
        let typed = ProfileValues {
            display_name: " Ann  Lee ".into(),
            about: "hi \n".into(),
            banner_color: Some("#C0506F".into()),
        };
        let stored = ProfileValues {
            display_name: "Ann Lee".into(),
            about: "hi".into(),
            banner_color: Some("#c0506f".into()),
        };
        assert_eq!(typed.normalized(), stored);
        let cleared = ProfileValues {
            banner_color: Some(String::new()),
            ..stored.clone()
        };
        assert_eq!(cleared.normalized().banner_color, None);
        let too_long = ProfileValues {
            display_name: "x".repeat(40),
            ..stored
        };
        assert_eq!(too_long.normalized().display_name, "x".repeat(40));
    }
}
