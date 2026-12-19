//! Account > Profile (UI-16): display name, about me and banner colour,
//! with a preview card and one Save profile button. The fields start from
//! the signed-in user's member row; Save sends only what changed.

use owncord_client::profile_input::{
    AboutError, DisplayNameError, MAX_ABOUT_CHARS, MAX_DISPLAY_NAME_CHARS, check_about,
    check_display_name,
};
use owncord_client::types::{SessionId, UserId};
use owncord_client::{ProfileChanges, ProfileEditError};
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
        self.loaded_for.is_some() && self.current(cx) != self.saved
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
        self.banner_color = values.banner_color.clone();
        self.saved = values;
        self.loaded_for = Some(who);
        self.state = SaveState::Idle;
    }

    /// Puts the fields back to what the server has.
    pub fn discard(&mut self, window: &mut gpui::Window, cx: &mut gpui::App) {
        if let Some(who) = self.loaded_for {
            self.load(who, self.saved.clone(), window, cx);
        }
    }

    /// The field problem to show under the fields, checked as the user
    /// types; `None` when both are fine.
    pub fn field_problem(&self, cx: &gpui::App) -> Option<Key> {
        let v = self.current(cx);
        if let Err(e) = check_display_name(&v.display_name) {
            return Some(name_problem(e));
        }
        check_about(&v.about)
            .err()
            .map(|_: AboutError| Key::ProfileAboutTooLong)
    }

    /// The changes to send: only fields that differ from the server's.
    pub fn changes(&self, cx: &gpui::App) -> ProfileChanges {
        let v = self.current(cx);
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

/// The counter beside a label: characters used and the most allowed.
pub fn counter(text: &str, max: usize) -> Text {
    Text::new(Key::ProfileCounter)
        .arg("count", text.chars().count().to_string())
        .arg("max", max.to_string())
}

/// The display name counter.
pub fn name_counter(text: &str) -> Text {
    counter(text, MAX_DISPLAY_NAME_CHARS)
}

/// The about counter.
pub fn about_counter(text: &str) -> Text {
    counter(text, MAX_ABOUT_CHARS)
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
    }
}
