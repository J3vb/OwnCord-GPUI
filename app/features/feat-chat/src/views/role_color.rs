//! The colour a role's own name is drawn in.

use gpui::{App, Hsla};
use owncord_client::types::RoleRow;
use owncord_ui::{Theme, parse_hex};

/// `role`'s colour, moved until it reads on the theme; the accent text for a
/// role without one, and while role colours are turned off.
pub(super) fn role_color(role: Option<&RoleRow>, cx: &App) -> Hsla {
    Theme::name_color(
        role.and_then(|r| r.color.as_deref()).and_then(parse_hex),
        cx,
    )
    .unwrap_or(Theme::of(cx).colors.accent_text)
}

#[cfg(test)]
mod tests {
    use owncord_client::types::RoleId;
    use owncord_ui::ThemeTokens;
    use owncord_ui::theme::Adjust;

    use super::*;

    #[gpui::test]
    fn a_role_colour_follows_the_theme_and_the_setting(cx: &mut gpui::TestAppContext) {
        owncord_ui::testing::init(cx);
        cx.update(|cx| {
            let mut role = RoleRow::new(RoleId::new(4).unwrap(), "Mods", 1);
            role.color = Some("#fff3a0".into());
            Theme::install(ThemeTokens::light(), cx);
            let light = role_color(Some(&role), cx);
            assert_ne!(light, parse_hex("#fff3a0").unwrap(), "pale on white");
            assert_ne!(light, Theme::of(cx).colors.accent_text);
            Theme::install(
                ThemeTokens::light().adjusted(Adjust {
                    role_colors: false,
                    ..Adjust::default()
                }),
                cx,
            );
            let accent = Theme::of(cx).colors.accent_text;
            assert_eq!(role_color(Some(&role), cx), accent);
            assert_eq!(role_color(None, cx), accent);
        });
    }
}
