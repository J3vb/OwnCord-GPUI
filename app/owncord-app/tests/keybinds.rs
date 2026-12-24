//! Every row of the Keybinds page has a key once the app's features have
//! bound theirs: a renamed or unbound action fails here instead of
//! silently dropping its row from the page.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

use feat_settings::keybinds::{GROUPS, chips};
use gpui::TestAppContext;
use owncord_ui::Text;

#[gpui::test]
fn every_keybinds_row_has_a_key_in_the_app(cx: &mut TestAppContext) {
    cx.update(|cx| {
        owncord_ui::overlay::bind_keys(cx);
        owncord_app::window::zoom::bind_keys(cx);
        owncord_app::follow::theme_keep::bind_keys(cx);
        feat_chat::actions::bind_keys(cx);
        feat_settings::actions::bind_keys(cx);
        feat_voice_ui::bind_keys(cx);
        for group in GROUPS {
            for row in group.rows {
                assert!(
                    !chips(row.keys, cx).is_empty(),
                    "{} has no key",
                    Text::new(row.label).resolve()
                );
            }
        }
    });
}
