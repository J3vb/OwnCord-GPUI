//! The sizes of the shell where a finger works it, and when such a screen is
//! a phone's.
//!
//! After J3vb/OwnCord's rules for touch in `Client/src/styles/app` (AGPL-3.0:
//! `deck-mobile.css`, `server-tree.css`) and its `isPhoneLayout` in
//! `Client/src/lib/ui/bottomSheet.ts`.

use gpui::{App, Global, Pixels, Size, px};

use super::{Density, Layout, Theme, ThemeTokens};

/// The least side of what a finger presses.
pub const FINGER: Pixels = px(44.);
/// A touch screen narrower than this is a phone's, and so is one lower than
/// [`PHONE_BELOW_H`].
const PHONE_BELOW_W: Pixels = px(900.);
/// See [`PHONE_BELOW_W`].
const PHONE_BELOW_H: Pixels = px(500.);
/// The most of a phone's width that a list over the chat takes.
const DRAWER_SHARE: f32 = 0.88;

/// Whether a finger works the app.
struct Touch(bool);

impl Global for Touch {}

impl Theme {
    /// Makes room for a finger, now and in every theme installed later.
    pub fn set_touch(on: bool, cx: &mut App) {
        cx.set_global(Touch(on));
        let tokens = *Self::of(cx);
        Self::install(tokens, cx);
    }
}

impl ThemeTokens {
    /// These with the sizes of the screen the app is on.
    #[must_use]
    pub fn for_screen(mut self, cx: &App) -> Self {
        if cx.try_global::<Touch>().is_some_and(|touch| touch.0) {
            self.layout.for_finger();
        }
        self
    }

    /// How message rows are laid out in a window of `size`: a phone has no
    /// Log, whoever chose it reads Cosy there.
    #[must_use]
    pub fn density(&self, size: Size<Pixels>) -> Density {
        match self.adjust.density {
            Density::Log if self.layout.phone(size) => Density::Cosy,
            chosen => chosen,
        }
    }
}

impl Layout {
    fn for_finger(&mut self) {
        self.touch = true;
        self.top_bar_height = px(52.);
        self.bottom_bar_height = px(50.);
    }

    /// Whether a window of `size` is a phone's: one list or chat at a time,
    /// and the lists slide over the chat.
    #[must_use]
    pub fn phone(&self, size: Size<Pixels>) -> bool {
        self.touch && (size.width < PHONE_BELOW_W || size.height < PHONE_BELOW_H)
    }

    /// The least height of a row that is `least` high for a mouse.
    #[must_use]
    pub fn row(&self, least: Pixels) -> Pixels {
        if self.touch { FINGER.max(least) } else { least }
    }

    /// The width of a list over the chat of a phone `window` wide.
    #[must_use]
    pub fn drawer(window: Pixels) -> Pixels {
        px(320.).min((window * DRAWER_SHARE).floor())
    }
}

#[cfg(test)]
mod tests {
    use gpui::{TestAppContext, size};

    use super::*;

    #[gpui::test]
    fn a_new_theme_keeps_the_room_for_a_finger(cx: &mut TestAppContext) {
        crate::testing::init(cx);
        cx.update(|cx| {
            assert!(!Theme::of(cx).layout.touch);
            Theme::set_touch(true, cx);
            Theme::install(ThemeTokens::light(), cx);
            let layout = Theme::of(cx).layout;
            assert!(layout.touch);
            assert_eq!(layout.row(px(24.)), FINGER);
            assert_eq!(
                *Theme::of(cx),
                ThemeTokens::light().for_screen(cx),
                "the same theme again is no change"
            );
        });
    }

    #[test]
    fn a_phone_is_a_small_touch_screen() {
        let mouse = ThemeTokens::dark().layout;
        let mut touch = mouse;
        touch.for_finger();
        let (upright, on_its_side) = (size(px(393.), px(852.)), size(px(932.), px(430.)));
        let tablet = size(px(1024.), px(768.));
        assert!(touch.phone(upright) && touch.phone(on_its_side));
        assert!(!touch.phone(tablet) && !mouse.phone(upright));
        assert!(touch.folds_tabs(size(px(834.), px(1194.))));
        assert!(!mouse.folds_tabs(size(px(834.), px(1194.))));
        let (mut finger, mut log) = (ThemeTokens::dark(), ThemeTokens::dark());
        log.adjust.density = Density::Log;
        finger.adjust.density = Density::Log;
        finger.layout = touch;
        assert_eq!(finger.density(upright), Density::Cosy);
        assert_eq!(finger.density(tablet), Density::Log);
        assert_eq!(log.density(upright), Density::Log);
        assert_eq!(Layout::drawer(px(393.)), px(320.));
        assert_eq!(Layout::drawer(px(320.)), px(281.));
    }
}
