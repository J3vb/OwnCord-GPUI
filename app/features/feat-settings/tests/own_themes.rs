//! Appearance > Your themes (UI-126): using, keeping, leaving and deleting a
//! theme of the user's own.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

mod common;

use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use common::{Actions, bounds, click, open, open_tab};
use feat_settings::SettingsWindow;
use gpui::{AppContext as _, TestAppContext, VisualTestContext, px, size};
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

/// The text a field of the editor shows.
fn typed(vcx: &mut VisualTestContext, field: &'static str, text: &str) {
    click(vcx, field);
    vcx.simulate_keystrokes("ctrl-a");
    vcx.simulate_input(text);
    vcx.run_until_parked();
}

#[gpui::test]
fn a_new_theme_is_made_from_a_few_colours(cx: &mut TestAppContext) {
    let (store, mut vcx) = page(cx);
    click(&mut vcx, "own-theme-new");
    bounds(&mut vcx, "own-theme-preview");
    // The page itself makes room.
    assert!(vcx.debug_bounds("own-theme-row-a").is_none());
    click(&mut vcx, "own-theme-save");
    bounds(&mut vcx, "own-theme-error");
    typed(&mut vcx, "own-theme-name", "Forest");
    typed(&mut vcx, "own-theme-chat", "#10201a");
    click(&mut vcx, "own-theme-save");
    let made = store.list().remove(1);
    assert_eq!(made.name, "Forest");
    let set: Vec<(&str, &str)> = made
        .colors
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    assert_eq!(set, [("bg-primary", "#10201a")], "only what was picked");
    // Back on the page, and not in use yet.
    bounds(&mut vcx, "own-theme-row-a");
    assert!(store.active().is_none());
}

/// Edge case: a theme from a file names every colour. Picking one replaces
/// what followed from the old one, and the rest stays as the file has it.
#[gpui::test]
fn picking_a_colour_takes_what_follows_along(cx: &mut TestAppContext) {
    let (store, mut vcx) = page(cx);
    let file = css(&store.list().remove(0));
    store.import("Full.css", &file, "dark", "").unwrap();
    let before = store.list().remove(1);
    let id = before.id.clone();
    let edit: &'static str = Box::leak(format!("own-theme-edit-{id}").into_boxed_str());
    vcx.run_until_parked();
    click(&mut vcx, edit);
    typed(&mut vcx, "own-theme-accent", "#112233");
    click(&mut vcx, "own-theme-save");
    let after = store.list().remove(1);
    assert_eq!(after.id, id);
    assert_eq!(after.colors.get("accent").unwrap(), "#112233");
    assert!(!after.colors.contains_key("accent-hover"));
    assert_eq!(after.colors.get("border"), before.colors.get("border"));
}

/// Edge case: leaving with changes, by a tab and by closing the window.
#[gpui::test]
fn leaving_the_editor_with_changes_asks_first(cx: &mut TestAppContext) {
    let (store, mut vcx) = page(cx);
    click(&mut vcx, "own-theme-edit-a");
    // Without changes it just goes.
    click(&mut vcx, "settings-tab-accessibility");
    assert!(vcx.debug_bounds("own-theme-editor").is_none());
    click(&mut vcx, "settings-tab-appearance");
    bounds(&mut vcx, "own-theme-row-a");
    click(&mut vcx, "own-theme-edit-a");
    typed(&mut vcx, "own-theme-name", "Plum");
    click(&mut vcx, "settings-tab-accessibility");
    click(&mut vcx, "settings-unsaved-cancel");
    bounds(&mut vcx, "own-theme-editor");
    click(&mut vcx, "settings-tab-accessibility");
    click(&mut vcx, "settings-unsaved-confirm");
    assert!(vcx.debug_bounds("own-theme-editor").is_none());
    assert_eq!(store.list()[0].name, "Evening plum");
}

/// The window closes to the tray over a theme being made: the editor is open
/// again, with everything in it, when the page is next shown. A theme that
/// was cancelled does not come back.
#[gpui::test]
fn an_unsaved_theme_comes_back_after_the_window_closes(cx: &mut TestAppContext) {
    let store = Arc::new(ThemeStore::new(Default::default(), None));
    let themes = Arc::clone(&store);
    cx.update(|cx| owncord_services::init_themes(themes, cx));
    let (view, fake, mut vcx, models) = open(cx);
    vcx.simulate_resize(size(px(1280.), px(1800.)));
    open_tab(&mut vcx, &models, SettingsTab::Appearance);
    click(&mut vcx, "own-theme-new");
    typed(&mut vcx, "own-theme-name", "Forest");
    typed(&mut vcx, "own-theme-chat", "#10201a");
    drop(view);
    vcx.update(|window, _| window.remove_window());
    vcx.run_until_parked();

    let (m, actions) = (models.clone(), Rc::clone(&fake));
    let (view, _, mut vcx) =
        owncord_ui::testing::open_window(cx, size(px(1280.), px(1800.)), move |w, cx| {
            cx.new(|cx| SettingsWindow::new(m, Rc::new(Actions(actions)), w, cx))
        });
    vcx.run_until_parked();
    bounds(&mut vcx, "own-theme-editor");
    click(&mut vcx, "own-theme-save");
    let made = store.list().remove(0);
    assert_eq!(made.name, "Forest");
    assert_eq!(made.colors.get("bg-primary").unwrap(), "#10201a");

    click(&mut vcx, "own-theme-new");
    typed(&mut vcx, "own-theme-name", "Not this one");
    click(&mut vcx, "own-theme-cancel");
    drop(view);
    vcx.update(|window, _| window.remove_window());
    vcx.run_until_parked();
    let (_view, _, mut vcx) =
        owncord_ui::testing::open_window(cx, size(px(1280.), px(1800.)), move |w, cx| {
            cx.new(|cx| SettingsWindow::new(models, Rc::new(Actions(fake)), w, cx))
        });
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("own-theme-editor").is_none());
}
