//! How forums are drawn: the user's choices, which hold for every forum and
//! are kept in the settings.

use gpui::App;
use owncord_client::settings::registry;

use crate::{MainContent, ViewModels};

/// How a forum lays out its posts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum ForumLayout {
    /// Cards beside each other.
    Cards,
    /// One line per post, in columns.
    #[default]
    List,
    /// A narrow list, with the open post in the rest of the width.
    Reader,
    /// Wide blocks under each other, with more of each post's text.
    Feed,
}

impl ForumLayout {
    /// Every layout, in the order of its buttons.
    pub const ALL: [Self; 4] = [Self::Cards, Self::List, Self::Reader, Self::Feed];

    /// Its name in the settings.
    pub fn id(self) -> &'static str {
        match self {
            Self::Cards => registry::FORUM_CARDS,
            Self::List => registry::FORUM_LIST,
            Self::Reader => registry::FORUM_READER,
            Self::Feed => registry::FORUM_FEED,
        }
    }

    /// The layout the settings call `id`.
    pub fn of_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|l| l.id() == id)
    }
}

/// The user's choices about forums.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ForumChoices {
    /// The layout.
    pub layout: ForumLayout,
    /// The guidelines are open.
    pub guidelines: bool,
}

impl ViewModels {
    /// Takes the user's choices about forums as the settings have them.
    pub fn set_forum_choices(&self, choices: ForumChoices, cx: &mut App) {
        self.forum_choices.update(cx, |now, cx| {
            if *now != choices {
                *now = choices;
                cx.notify();
            }
        });
    }

    /// Whether the open post gets the room and the main pane only what a
    /// list needs.
    pub fn reads_beside(&self, cx: &App) -> bool {
        self.main_content(cx) == Some(MainContent::Forum)
            && self.forum_choices.read(cx).layout == ForumLayout::Reader
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_settings_take_every_layout_and_start_with_the_default() {
        let store = owncord_client::SettingsStore::new();
        let kept =
            |s: &owncord_client::SettingsStore| ForumLayout::of_id(&s.text(registry::FORUM_LAYOUT));
        assert_eq!(kept(&store), Some(ForumLayout::default()));
        for layout in ForumLayout::ALL {
            let value = owncord_client::SettingValue::Text(layout.id().into());
            assert!(store.set(registry::FORUM_LAYOUT, value).is_ok());
            assert_eq!(kept(&store), Some(layout));
        }
    }
}
