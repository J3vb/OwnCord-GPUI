//! Account standing, appeals and My reports (UI-117).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

mod common;

use std::rc::Rc;

use common::{Fake, bounds, click, open, open_tab, session};
use gpui::{Entity, TestAppContext, VisualTestContext, px, size};
use owncord_client::moderation::ModerationError;
use owncord_client::types::{DeltaGroup, DeltaKind, ModerationChanges, Rev};
use owncord_viewmodel::{SettingsTab, ViewModels};

const WARNING: &str = r#"{"id":7,"kind":"warning","reason":"Links","created_at":"2026-12-05 10:00:00",
    "acknowledged_at":"2026-12-05 11:00:00","appealable":false,"appeal":{"id":"x","state":"open"}}"#;
const TIMEOUT: &str = r#"{"id":8,"kind":"timeout","reason":"","created_at":"2026-12-06 10:00:00",
    "expires_at":"2026-12-06 11:00:00","appealable":true}"#;
const APPEAL: &str = r#"{"id":"x","action_kind":"warning","state":"assigned","decision_note":null,
    "created_at":"2026-12-05 12:00:00","decided_at":null}"#;
const ERASED: &str = r#"{"id":"old","action_kind":"","state":"withdrawn","decision_note":null,
    "created_at":"2026-11-05 12:00:00","decided_at":null}"#;
const REPORT: &str = r#"{"id":"r","target_type":"user","reason":"spam","state":"open","outcome":"",
    "created_at":"2026-12-05 12:00:00","closed_at":null}"#;

fn page(cx: &mut TestAppContext) -> (Rc<Fake>, VisualTestContext, Entity<ViewModels>) {
    let (_, fake, vcx, models) = open(cx);
    vcx.simulate_resize(size(px(1280.), px(1600.)));
    let s = &fake.standing;
    s.history_is(&format!("{TIMEOUT},{WARNING}"));
    s.appeals_are(&format!("{APPEAL},{ERASED}"));
    s.reports_are(REPORT);
    (fake, vcx, models)
}

fn shows(vcx: &mut VisualTestContext, name: &'static str) -> bool {
    vcx.run_until_parked();
    vcx.debug_bounds(name).is_some()
}

#[gpui::test]
fn an_appeal_stands_under_its_action(cx: &mut TestAppContext) {
    let (fake, mut vcx, models) = page(cx);
    assert!(fake.standing.calls().is_empty(), "nothing before it shows");
    open_tab(&mut vcx, &models, SettingsTab::PrivacySafety);
    assert_eq!(fake.standing.calls(), ["appeals", "history", "reports"]);
    assert!(shows(&mut vcx, "standing-good"));
    assert!(shows(&mut vcx, "standing-appeal-8"));
    assert!(!shows(&mut vcx, "standing-appeal-7"), "appealed already");
    let (row, withdraw) = (
        bounds(&mut vcx, "standing-action-7"),
        bounds(&mut vcx, "standing-withdraw-x"),
    );
    assert!(row.contains(&withdraw.center()));
    assert!(!shows(&mut vcx, "standing-withdraw-old"));
    assert!(shows(&mut vcx, "standing-report-r"));

    // Another tab: nothing is kept, so coming back reads again.
    open_tab(&mut vcx, &models, SettingsTab::Appearance);
    open_tab(&mut vcx, &models, SettingsTab::PrivacySafety);
    assert_eq!(fake.standing.calls(), ["appeals", "history", "reports"]);
}

/// The text stays until the server has the appeal.
#[gpui::test]
fn a_refused_appeal_keeps_its_text(cx: &mut TestAppContext) {
    let (fake, mut vcx, models) = page(cx);
    open_tab(&mut vcx, &models, SettingsTab::PrivacySafety);
    click(&mut vcx, "standing-appeal-8");
    vcx.simulate_input("I was not there");
    fake.standing.calls();
    fake.standing.refuse(Some(ModerationError::RateLimited));
    click(&mut vcx, "appeal-confirm");
    assert!(shows(&mut vcx, "appeal-error"));
    fake.standing.refuse(None);
    fake.standing.calls();
    click(&mut vcx, "appeal-confirm");
    assert!(!shows(&mut vcx, "appeal"));
    assert_eq!(
        fake.standing.calls(),
        ["appeal 8 I was not there", "appeals", "history"]
    );
}

/// Edge case: Escape closes the window with a half-written appeal, and the
/// next one about the same action goes on with it. Cancel drops it.
#[gpui::test]
fn escape_does_not_lose_a_half_written_appeal(cx: &mut TestAppContext) {
    let (fake, mut vcx, models) = page(cx);
    open_tab(&mut vcx, &models, SettingsTab::PrivacySafety);
    click(&mut vcx, "standing-appeal-8");
    vcx.simulate_input("I was not there");
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert!(!shows(&mut vcx, "appeal"));
    click(&mut vcx, "standing-appeal-8");
    click(&mut vcx, "appeal-cancel");
    click(&mut vcx, "standing-appeal-8");
    vcx.simulate_input("Sorry");
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    click(&mut vcx, "standing-appeal-8");
    fake.standing.calls();
    click(&mut vcx, "appeal-confirm");
    assert_eq!(fake.standing.calls()[0], "appeal 8 Sorry");
}

#[gpui::test]
fn an_appeal_is_taken_back_after_a_question(cx: &mut TestAppContext) {
    let (fake, mut vcx, models) = page(cx);
    open_tab(&mut vcx, &models, SettingsTab::PrivacySafety);
    fake.standing.calls();
    click(&mut vcx, "standing-withdraw-x");
    assert!(fake.standing.calls().is_empty());
    fake.standing.refuse(Some(ModerationError::Changed));
    click(&mut vcx, "standing-withdraw-confirm");
    assert_eq!(fake.standing.calls(), ["appeals", "history", "withdraw x"]);
    assert!(shows(&mut vcx, "standing-withdraw-error"));
}

#[gpui::test]
fn a_change_reads_again_and_a_failure_keeps_what_shows(cx: &mut TestAppContext) {
    let (fake, mut vcx, models) = page(cx);
    open_tab(&mut vcx, &models, SettingsTab::PrivacySafety);
    fake.standing.calls();
    fake.standing.fail_reads(true);
    let kind = DeltaKind::ModerationChanged {
        changes: ModerationChanges {
            own: 1,
            ..ModerationChanges::default()
        },
    };
    models.update(&mut vcx, |m, cx| {
        m.apply_group(DeltaGroup::new(session(), Rev(2), vec![kind]), cx);
    });
    vcx.run_until_parked();
    assert_eq!(fake.standing.calls(), ["appeals", "history"]);
    assert!(shows(&mut vcx, "standing-action-7"));
    fake.standing.fail_reads(false);
    click(&mut vcx, "standing-history-retry");
    assert!(!shows(&mut vcx, "standing-history-retry"));
}
