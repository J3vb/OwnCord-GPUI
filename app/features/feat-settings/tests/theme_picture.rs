//! The background picture in the theme editor (UI-126).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::disallowed_methods,
    reason = "G-071: integration-test helpers are not #[test] fns; the files are the test's own"
)]

mod common;

use std::path::PathBuf;
use std::sync::Arc;

use common::{bounds, click, open, open_tab};
use gpui::{Modifiers, MouseButton, TestAppContext, VisualTestContext, px, size};
use owncord_client::images::encode_png;
use owncord_client::themes::{SavedTheme, ThemePictureDir, ThemePictures, ThemeStore, ThemesFile};
use owncord_viewmodel::SettingsTab;

struct Page {
    dir: PathBuf,
    store: Arc<ThemeStore>,
    vcx: VisualTestContext,
}

impl Drop for Page {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.dir).ok();
    }
}

impl Page {
    /// The editor of the one theme there is; its id is `a`.
    fn open(name: &str, cx: &mut TestAppContext) -> Self {
        let dir = std::env::temp_dir().join(format!("oc-themes-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let pixels = [10, 200, 90, 255].repeat(64 * 32);
        std::fs::write(dir.join("wall.png"), encode_png(64, 32, &pixels).unwrap()).unwrap();
        std::fs::write(dir.join("notes.png"), b"no picture").unwrap();
        let file = ThemesFile {
            themes: vec![SavedTheme {
                id: "a".into(),
                name: "Evening plum".into(),
                base: "midnight".into(),
                ..SavedTheme::default()
            }],
            ..ThemesFile::default()
        };
        let pictures = ThemePictures::new(ThemePictureDir::new(dir.join("themes")));
        let store = Arc::new(ThemeStore::new(file, None).with_pictures(pictures));
        let themes = Arc::clone(&store);
        cx.update(|cx| owncord_services::init_themes(themes, cx));
        let (_, _, mut vcx, models) = open(cx);
        vcx.simulate_resize(size(px(1280.), px(1800.)));
        open_tab(&mut vcx, &models, SettingsTab::Appearance);
        click(&mut vcx, "own-theme-edit-a");
        Self { dir, store, vcx }
    }

    fn choose(&mut self, file: &str) {
        click(&mut self.vcx, "theme-picture-choose");
        let path = self.dir.join(file);
        self.vcx.simulate_path_prompt_response(|_| Some(vec![path]));
        self.vcx.run_until_parked();
    }

    /// The copies in the app's own folder.
    fn copies(&self) -> usize {
        std::fs::read_dir(self.dir.join("themes")).map_or(0, Iterator::count)
    }
}

#[gpui::test]
fn a_picture_is_copied_shown_and_saved_with_its_theme(cx: &mut TestAppContext) {
    let mut p = Page::open("save", cx);
    assert!(p.vcx.debug_bounds("theme-picture-dim").is_none());
    p.choose("wall.png");
    bounds(&mut p.vcx, "theme-picture-thumb");
    bounds(&mut p.vcx, "backdrop");
    click(&mut p.vcx, "own-theme-save");
    let picture = p.store.list().remove(0).picture.unwrap();
    assert_eq!((picture.dim, picture.blur), (60, 0));
    assert_eq!(p.copies(), 1);
    // It is there again the next time, and Remove takes it from the theme
    // and from the disk.
    click(&mut p.vcx, "own-theme-edit-a");
    bounds(&mut p.vcx, "theme-picture-thumb");
    click(&mut p.vcx, "theme-picture-remove");
    assert!(p.vcx.debug_bounds("backdrop").is_none());
    click(&mut p.vcx, "own-theme-save");
    assert!(p.store.list().remove(0).picture.is_none());
    assert_eq!(p.copies(), 0);
}

/// Edge case: a picture picked and then not saved leaves no copy behind.
#[gpui::test]
fn cancel_leaves_no_copy(cx: &mut TestAppContext) {
    let mut p = Page::open("cancel", cx);
    p.choose("wall.png");
    assert_eq!(p.copies(), 1);
    click(&mut p.vcx, "own-theme-cancel");
    assert_eq!(p.copies(), 0);
    assert!(p.store.list().remove(0).picture.is_none());
}

/// Edge case: a file that is no picture says so, and the one before stays.
#[gpui::test]
fn a_file_that_is_no_picture_changes_nothing(cx: &mut TestAppContext) {
    let mut p = Page::open("odd", cx);
    p.choose("wall.png");
    p.choose("notes.png");
    bounds(&mut p.vcx, "theme-picture-error");
    bounds(&mut p.vcx, "theme-picture-thumb");
    click(&mut p.vcx, "own-theme-save");
    assert!(p.store.list().remove(0).picture.is_some());
}

/// Edge case: Blur is moved while the next picture is still picked or copied.
/// It draws the old one again, and the new one comes all the same.
#[gpui::test]
fn moving_blur_does_not_drop_the_next_picture(cx: &mut TestAppContext) {
    let mut p = Page::open("blur", cx);
    p.choose("wall.png");
    let blur = bounds(&mut p.vcx, "theme-picture-blur").center();
    for step in 0..6 {
        let before = p.copies();
        click(&mut p.vcx, "theme-picture-choose");
        // Held before the file is picked: any other event would wait for the
        // copy to end.
        p.vcx
            .simulate_mouse_down(blur, MouseButton::Left, Modifiers::none());
        let path = p.dir.join("wall.png");
        (p.vcx).simulate_path_prompt_response(|_| Some(vec![path]));
        for _ in 0..step {
            p.vcx.executor().tick();
        }
        p.vcx
            .simulate_mouse_up(blur, MouseButton::Left, Modifiers::none());
        p.vcx.run_until_parked();
        assert_eq!(p.copies(), before + 1, "let go after {step} steps");
    }
    click(&mut p.vcx, "own-theme-save");
    assert!(
        p.vcx.debug_bounds("own-theme-editor").is_none(),
        "Save works"
    );
    assert!(p.store.list().remove(0).picture.unwrap().blur > 0);
}
