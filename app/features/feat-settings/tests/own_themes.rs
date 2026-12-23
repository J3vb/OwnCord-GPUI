//! Appearance > Your themes (UI-126): using, keeping, leaving and deleting a
//! theme of the user's own.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

mod common;

use std::sync::Arc;
use std::time::Duration;

use common::{bounds, click, open, open_tab};
use gpui::{TestAppContext, VisualTestContext, px, size};
use owncord_client::themes::{SavedTheme, ThemeStore};
use owncord_services::ThemeDesk;
use owncord_services::themes::{KEEP_SECONDS, css, tokens};
use owncord_ui::theme::to_hex;
use owncord_viewmodel::SettingsTab;

/// Appearance with one theme of the user's own; its id is `a`.
fn page(cx: &mut TestAppContext) -> (Arc<ThemeStore>, VisualTestContext) {
    let store = Arc::new(ThemeStore::new(
        owncord_client::themes::ThemesFile {
            themes: vec![SavedTheme {
                id: "a".into(),
                name: "Evening plum".into(),
                base: "midnight".into(),
                colors: [("accent".into(), "#e58fd0".into())].into(),
                picture: None,
            }],
            ..Default::default()
        },
        None,
    ));
    let themes = Arc::clone(&store);
    cx.update(|cx| owncord_services::init_themes(themes, cx));
    let (_, _, mut vcx, models) = open(cx);
    // The whole page in view: nothing to scroll under the sample chat.
    vcx.simulate_resize(size(px(1280.), px(1800.)));
    open_tab(&mut vcx, &models, SettingsTab::Appearance);
    (store, vcx)
}

fn left(vcx: &mut VisualTestContext) -> Option<u32> {
    vcx.update(|_, cx| ThemeDesk::get(cx).unwrap().read(cx).left())
}

#[gpui::test]
fn a_theme_is_used_kept_and_turned_off(cx: &mut TestAppContext) {
    let (store, mut vcx) = page(cx);
    click(&mut vcx, "own-theme-use-a");
    assert_eq!(store.active().unwrap().id, "a");
    assert_eq!(left(&mut vcx), Some(KEEP_SECONDS));
    vcx.update(|_, cx| ThemeDesk::get(cx).unwrap().update(cx, ThemeDesk::keep));
    vcx.executor()
        .advance_clock(Duration::from_secs(u64::from(KEEP_SECONDS) + 1));
    vcx.run_until_parked();
    assert_eq!(store.active().unwrap().id, "a", "kept");
    // The same button turns it off.
    click(&mut vcx, "own-theme-use-a");
    assert!(store.active().is_none());
    // A built-in theme takes its place too.
    click(&mut vcx, "own-theme-use-a");
    click(&mut vcx, "settings-theme-light");
    assert!(store.active().is_none() && left(&mut vcx).is_none());
}

/// Edge case: nobody answers, as when the theme hid the screen.
#[gpui::test]
fn a_theme_nobody_keeps_goes_away(cx: &mut TestAppContext) {
    let (store, mut vcx) = page(cx);
    click(&mut vcx, "own-theme-use-a");
    vcx.executor()
        .advance_clock(Duration::from_secs(u64::from(KEEP_SECONDS) - 1));
    vcx.run_until_parked();
    assert_eq!(left(&mut vcx), Some(1));
    assert!(store.active().is_some());
    vcx.executor().advance_clock(Duration::from_secs(1));
    vcx.run_until_parked();
    assert!(store.active().is_none() && left(&mut vcx).is_none());
}

#[gpui::test]
fn deleting_asks_first(cx: &mut TestAppContext) {
    let (store, mut vcx) = page(cx);
    bounds(&mut vcx, "own-theme-row-a");
    click(&mut vcx, "own-theme-delete-a");
    click(&mut vcx, "own-theme-delete-cancel");
    assert_eq!(store.list().len(), 1);
    click(&mut vcx, "own-theme-delete-a");
    click(&mut vcx, "own-theme-delete-confirm");
    assert!(store.list().is_empty());
    assert!(vcx.debug_bounds("own-theme-row-a").is_none());
}

/// A copied theme holds every colour, so it looks the same over any
/// built-in theme.
#[gpui::test]
fn a_copied_theme_imports_as_it_looks(cx: &mut TestAppContext) {
    let (store, mut vcx) = page(cx);
    click(&mut vcx, "own-theme-copy-a");
    let copied = vcx.read_from_clipboard().and_then(|c| c.text()).unwrap();
    let theme = store.list().remove(0);
    assert_eq!(copied, css(&theme));
    assert!(copied.contains("--accent: #e58fd0;"), "{copied}");
    store.import("Copy.css", &copied, "light", "").unwrap();
    let again = store.list().remove(1);
    let (a, b) = (tokens(&theme).colors, tokens(&again).colors);
    for name in owncord_client::themes::THEME_COLORS {
        let hex = |c: &owncord_ui::theme::Colors| to_hex(c.named(name).unwrap());
        assert_eq!(hex(&a), hex(&b), "{name}");
    }
}
