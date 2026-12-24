//! My uploads (UI-42): the list, its order and search, and removing a file.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

mod common;

use std::rc::Rc;
use std::time::Duration;

use common::{Fake, bounds, click, open, open_tab};
use feat_settings::my_uploads::SEARCH_DELAY;
use gpui::{Entity, TestAppContext, VisualTestContext, px, size};
use owncord_client::my_uploads::{UploadSort, UploadState, UploadsError};
use owncord_viewmodel::{SettingsTab, ViewModels, fixtures};

fn page(cx: &mut TestAppContext) -> (Rc<Fake>, VisualTestContext, Entity<ViewModels>) {
    let (_, fake, vcx, models) = open(cx);
    vcx.simulate_resize(size(px(1280.), px(1200.)));
    let f = &fake.uploads;
    f.file(
        "a",
        "cat.png",
        100,
        UploadState::Message,
        Some(fixtures::GENERAL),
    );
    f.file("b", "me.png", 300, UploadState::Avatar, None);
    f.file("c", "notes.txt", 200, UploadState::Pending, None);
    (fake, vcx, models)
}

fn shows(vcx: &mut VisualTestContext, name: &'static str) -> bool {
    vcx.run_until_parked();
    vcx.debug_bounds(name).is_some()
}

#[gpui::test]
fn the_list_pages_sorts_and_searches(cx: &mut TestAppContext) {
    let (fake, mut vcx, models) = page(cx);
    let f = &fake.uploads;
    assert!(f.queries().is_empty(), "nothing is asked before it shows");
    open_tab(&mut vcx, &models, SettingsTab::MyUploads);
    bounds(&mut vcx, "uploads-usage");
    assert!(shows(&mut vcx, "uploads-file-a"));
    assert!(shows(&mut vcx, "uploads-remove-a"));
    // A picture in use has no Remove.
    assert!(shows(&mut vcx, "uploads-file-b"));
    assert!(!shows(&mut vcx, "uploads-remove-b"));
    assert!(!shows(&mut vcx, "uploads-file-c"));
    click(&mut vcx, "uploads-more");
    assert!(shows(&mut vcx, "uploads-file-c"));
    assert!(!shows(&mut vcx, "uploads-more"));

    click(&mut vcx, "settings-uploads-largest");
    assert_eq!(f.queries().last().unwrap().sort, UploadSort::Largest);
    let (b, c) = (
        bounds(&mut vcx, "uploads-file-b"),
        bounds(&mut vcx, "uploads-file-c"),
    );
    assert!(b.top() < c.top(), "largest first");

    let asked = f.queries().len();
    click(&mut vcx, "uploads-search");
    vcx.simulate_input("not");
    vcx.run_until_parked();
    assert_eq!(f.queries().len(), asked, "not on every letter");
    vcx.executor().advance_clock(SEARCH_DELAY);
    assert!(shows(&mut vcx, "uploads-file-c"));
    assert!(!shows(&mut vcx, "uploads-file-b"));
    assert_eq!(f.queries().len(), asked + 1);
}

/// The rows show thumbnails, so the server's small preview is enough; a GIF
/// has none, and a file that is no picture is not asked for.
#[gpui::test]
fn the_list_asks_for_small_previews(cx: &mut TestAppContext) {
    let (fake, mut vcx, models) = page(cx);
    let used = UploadState::Message;
    fake.uploads.file("d", "party.gif", 400, used, None);
    open_tab(&mut vcx, &models, SettingsTab::MyUploads);
    click(&mut vcx, "uploads-more");
    assert!(shows(&mut vcx, "uploads-file-d"));
    let asked = [("a", true), ("b", true), ("d", false)];
    let asked = asked.map(|(id, preview)| (id.to_owned(), preview));
    assert_eq!(*fake.pictures.borrow(), asked.into());
}

#[gpui::test]
fn a_failed_page_can_be_asked_again(cx: &mut TestAppContext) {
    let (fake, mut vcx, models) = page(cx);
    fake.uploads.fail_list(true);
    open_tab(&mut vcx, &models, SettingsTab::MyUploads);
    fake.uploads.fail_list(false);
    click(&mut vcx, "uploads-retry");
    assert!(shows(&mut vcx, "uploads-file-a"));
}

/// A page asked for before a remove still has the file in it.
#[gpui::test]
fn a_removed_file_stays_away(cx: &mut TestAppContext) {
    let (fake, mut vcx, models) = page(cx);
    let f = &fake.uploads;
    open_tab(&mut vcx, &models, SettingsTab::MyUploads);
    click(&mut vcx, "settings-uploads-largest");
    click(&mut vcx, "uploads-remove-c");
    click(&mut vcx, "uploads-remove-cancel");
    assert!(f.removed().is_empty(), "it asks first");

    f.hold();
    click(&mut vcx, "uploads-more");
    click(&mut vcx, "uploads-remove-c");
    click(&mut vcx, "uploads-remove-confirm");
    assert_eq!(f.removed(), ["c"]);
    assert!(!shows(&mut vcx, "uploads-file-c"));
    f.release();
    assert!(shows(&mut vcx, "uploads-file-a"));
    assert!(!shows(&mut vcx, "uploads-file-c"));
}

#[gpui::test]
fn a_file_already_gone_leaves_and_one_in_use_says_so(cx: &mut TestAppContext) {
    let (fake, mut vcx, models) = page(cx);
    let f = &fake.uploads;
    open_tab(&mut vcx, &models, SettingsTab::MyUploads);
    f.fail_remove(Some(UploadsError::InUse));
    let before = bounds(&mut vcx, "uploads-file-a").size.height;
    click(&mut vcx, "uploads-remove-a");
    click(&mut vcx, "uploads-remove-confirm");
    let after = bounds(&mut vcx, "uploads-file-a").size.height;
    assert!(after > before, "the reason shows under the name");
    f.fail_remove(Some(UploadsError::Gone));
    click(&mut vcx, "uploads-remove-a");
    click(&mut vcx, "uploads-remove-confirm");
    assert!(!shows(&mut vcx, "uploads-file-a"));

    // Coming back starts afresh.
    open_tab(&mut vcx, &models, SettingsTab::About);
    open_tab(&mut vcx, &models, SettingsTab::MyUploads);
    vcx.executor().advance_clock(Duration::from_secs(1));
    assert!(shows(&mut vcx, "uploads-file-a"));
}
