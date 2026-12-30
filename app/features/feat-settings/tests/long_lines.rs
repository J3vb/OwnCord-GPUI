//! Long lines beside a button wrap: in a narrow window too, nothing leaves its
//! place.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

mod common;

use common::{bounds, click, open, open_tab, reveal};
use gpui::{TestAppContext, px, size};
use owncord_client::ProfileEditError;
use owncord_viewmodel::SettingsTab;

#[gpui::test]
fn a_long_line_stays_beside_its_button(cx: &mut TestAppContext) {
    let (view, fake, mut vcx, models) = open(cx);
    vcx.simulate_resize(size(px(830.), px(900.)));
    open_tab(&mut vcx, &models, SettingsTab::Account);
    common::open_editor(&mut vcx);
    vcx.update(|window, cx| {
        view.update(cx, |v, cx| v.pick_banner(Some("#2f6f8f"), window, cx));
    });
    *fake.profile_fails.borrow_mut() = Some(ProfileEditError::TimedOut);
    click(&mut vcx, "settings-profile-save");
    let page = bounds(&mut vcx, "settings-page");
    let line = bounds(&mut vcx, "settings-profile-status");
    let form = bounds(&mut vcx, "settings-profile-name");
    assert!(line.right() <= form.right() + px(1.), "{line:?} {form:?}");
    reveal(&mut vcx, "account-delete");
    let delete = bounds(&mut vcx, "account-delete");
    assert!(delete.right() <= page.right(), "{delete:?} {page:?}");
}
