//! The profile's picture and banner, each with its buttons.

use gpui::{Context, Div};
use owncord_client::types::PicturePlace;
use owncord_ui::Key;

use super::ProfilePage;

impl ProfilePage {
    /// The buttons of the profile picture and of the banner.
    pub(super) fn picture_rows(&self, cx: &mut Context<Self>) -> (Div, Div) {
        let (has_picture, has_banner) = self.own_row(cx).map_or((false, false), |(_, _, row)| {
            (row.avatar.is_some(), row.banner.is_some())
        });
        let avatar = self.picture_buttons(
            "settings-avatar",
            PicturePlace::Avatar,
            [Key::PictureChange, Key::PictureRemove],
            has_picture,
            cx,
        );
        let banner = self.picture_buttons(
            "settings-banner-picture",
            PicturePlace::Banner,
            [Key::PictureChangeBanner, Key::PictureRemoveBanner],
            has_banner,
            cx,
        );
        (avatar, banner)
    }
}
