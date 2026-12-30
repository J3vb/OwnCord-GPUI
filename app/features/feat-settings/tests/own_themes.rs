//! Appearance > Your themes (UI-126): using, keeping, leaving and deleting a
//! theme of the user's own.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

mod common;

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use common::{Actions, bounds, click, open, open_tab, press};
use feat_settings::SettingsWindow;
use gpui::{AppContext as _, TestAppContext, VisualTestContext, px, size};
use owncord_bridge::{RuntimeSlot, Tokio};
use owncord_client::themes::{MAX_THEMES, SavedTheme, ThemeStore};
use owncord_services::ThemeDesk;
use owncord_services::themes::{KEEP_SECONDS, css, tokens};
use owncord_ui::theme::to_hex;
use owncord_viewmodel::SettingsTab;

/// Appearance with one theme of the user's own; its id is `a`.
fn page(cx: &mut TestAppContext) -> (Arc<ThemeStore>, VisualTestContext) {
    let store = one_theme(cx);
    let (_, _, mut vcx, models) = open(cx);
    // The whole page in view: nothing to scroll under the sample chat.
    vcx.simulate_resize(size(px(1280.), px(1800.)));
    open_tab(&mut vcx, &models, SettingsTab::Appearance);
    (store, vcx)
}

fn one_theme(cx: &mut TestAppContext) -> Arc<ThemeStore> {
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
    store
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

/// Edge case: a place that cannot be written to.
#[gpui::test]
#[expect(
    clippy::disallowed_methods,
    reason = "the file is written on real runtime threads, outside the test clock"
)]
fn an_exported_theme_says_where_it_went(cx: &mut TestAppContext) {
    let (store, mut vcx) = page(cx);
    vcx.executor().allow_parking();
    vcx.update(|_, cx| Tokio::init(cx, RuntimeSlot::build().unwrap()));
    let dir = std::env::temp_dir().join(format!("oc-theme-export-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut export = |to: PathBuf| {
        let before = vcx.update(|_, cx| owncord_ui::toast::shown(cx).len());
        click(&mut vcx, "own-theme-export-a");
        vcx.simulate_new_path_selection(|_| Some(to));
        for _ in 0..500 {
            vcx.run_until_parked();
            let shown = vcx.update(|_, cx| owncord_ui::toast::shown(cx));
            if shown.len() > before {
                return shown.last().unwrap().message.clone();
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("nothing was said");
    };
    let file = dir.join("plum.css");
    assert_eq!(export(file.clone()), "Saved plum.css");
    let written = std::fs::read_to_string(&file).unwrap();
    assert_eq!(written, css(&store.list()[0]));
    let nowhere = dir.join("none").join("plum.css");
    assert_eq!(
        export(nowhere),
        "Couldn't save the theme file. Try another folder, or free up disk space."
    );
    vcx.update(|_, cx| Tokio::shutdown(cx, Duration::from_secs(1)));
    std::fs::remove_dir_all(&dir).unwrap();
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

/// Edge case: the list is full, so the two buttons take no click. The page
/// says why until one is deleted.
#[gpui::test]
fn a_full_list_says_why_nothing_can_be_added(cx: &mut TestAppContext) {
    let (store, mut vcx) = page(cx);
    let name = "own-themes-full";
    assert!(vcx.debug_bounds(name).is_none());
    let copy = css(&store.list().remove(0));
    while store.list().len() < MAX_THEMES {
        store.import("Copy.css", &copy, "light", "").unwrap();
    }
    click(&mut vcx, "settings-tab-accessibility");
    click(&mut vcx, "settings-tab-appearance");
    bounds(&mut vcx, name);
    click(&mut vcx, "own-theme-delete-a");
    click(&mut vcx, "own-theme-delete-confirm");
    assert!(vcx.debug_bounds(name).is_none());
}

/// Edge case: a colour field left with something else in it says what one
/// looks like, not while it is still typed.
#[gpui::test]
fn a_wrong_colour_code_is_named_once_the_field_is_left(cx: &mut TestAppContext) {
    let (_, mut vcx) = page(cx);
    let problem = "settings-accent-hex-problem";
    typed(&mut vcx, "settings-accent-hex", "#ff7");
    assert!(vcx.debug_bounds(problem).is_none(), "still typing");
    press(&mut vcx, "tab");
    bounds(&mut vcx, problem);
    typed(&mut vcx, "settings-accent-hex", "#ff7a45");
    press(&mut vcx, "tab");
    assert!(vcx.debug_bounds(problem).is_none());
}

/// Edge case: a window with no room beside the page. The buttons of a theme
/// and the parts of its editor go on more lines, none leaves the page.
#[gpui::test]
fn a_theme_fits_a_small_window(cx: &mut TestAppContext) {
    fn inside(vcx: &mut VisualTestContext, names: &[&'static str]) {
        let page = bounds(vcx, "settings-page");
        for name in names {
            let b = bounds(vcx, name);
            assert!(
                b.left() >= page.left() && b.right() <= page.right(),
                "{name} {b:?} in {page:?}"
            );
        }
    }
    let (_, mut vcx) = page(cx);
    for (w, h) in [(640., 480.), (320., 240.)] {
        vcx.simulate_resize(size(px(w), px(h)));
        vcx.run_until_parked();
        inside(
            &mut vcx,
            &[
                "own-theme-use-a",
                "own-theme-edit-a",
                "own-theme-copy-a",
                "own-theme-export-a",
                "own-theme-delete-a",
            ],
        );
        click(&mut vcx, "own-theme-edit-a");
        inside(
            &mut vcx,
            &[
                "own-theme-name",
                "own-theme-cancel",
                "own-theme-save",
                "own-theme-preview",
                "own-theme-chat",
                "own-theme-accent",
                "theme-picture-choose",
            ],
        );
        click(&mut vcx, "own-theme-cancel");
    }
}

/// Edge case: Edit profile in the menu, with changes to a theme. The question
/// has the keyboard, so Enter keeps editing.
#[gpui::test]
fn edit_profile_leaves_the_keyboard_on_the_question(cx: &mut TestAppContext) {
    let (_, mut vcx) = page(cx);
    click(&mut vcx, "own-theme-edit-a");
    typed(&mut vcx, "own-theme-name", "Plum");
    click(&mut vcx, "settings-edit-profile");
    bounds(&mut vcx, "settings-unsaved-cancel");
    press(&mut vcx, "enter");
    assert!(vcx.debug_bounds("settings-unsaved-cancel").is_none());
    bounds(&mut vcx, "own-theme-editor");
}
