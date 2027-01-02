//! Diagnostics & logs (UI-43): the connection test, what is copied, and the
//! log view.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

mod common;

use std::cell::Cell;
use std::rc::Rc;

use common::{Fake, bounds, click, open, open_tab, reveal, session};
use feat_settings::bad_ending::BadEnding;
use feat_settings::diagnostics::LOOK;
use gpui::{Entity, TestAppContext, VisualTestContext, px, size};
use owncord_client::connection_test::{StageDetail, StageResult, StageStatus, TestStage};
use owncord_client::last_run::{Ending, LastRun};
use owncord_client::logs::{LogLevel, LogLine};
use owncord_client::settings::registry;
use owncord_client::support::ReportParts;
use owncord_client::types::ShareTest;
use owncord_services::{SupportDesk, init_support};
use owncord_ui::testing::open_window;
use owncord_viewmodel::{SettingsTab, ViewModels};

fn page(cx: &mut TestAppContext) -> (Rc<Fake>, VisualTestContext, Entity<ViewModels>) {
    let (_, fake, mut vcx, models) = open(cx);
    vcx.simulate_resize(size(px(1280.), px(1300.)));
    open_tab(&mut vcx, &models, SettingsTab::Logs);
    (fake, vcx, models)
}

fn shows(vcx: &mut VisualTestContext, name: &'static str) -> bool {
    vcx.run_until_parked();
    vcx.debug_bounds(name).is_some()
}

fn copied(vcx: &mut VisualTestContext) -> String {
    vcx.read_from_clipboard()
        .and_then(|c| c.text())
        .unwrap_or_default()
}

/// Every step ended, the microphone's with a failure.
fn all_steps() -> Vec<StageResult> {
    TestStage::ALL
        .into_iter()
        .map(|stage| {
            let (status, detail) = match stage {
                TestStage::Microphone => (StageStatus::Failed, StageDetail::MicrophoneMissing),
                _ => (StageStatus::Passed, StageDetail::ServerReached),
            };
            StageResult {
                stage,
                status,
                detail,
            }
        })
        .collect()
}

fn line(level: LogLevel, text: &str) -> LogLine {
    LogLine {
        at_ms: 1_797_942_131_204,
        level,
        part: "net".into(),
        text: text.into(),
    }
}

#[gpui::test]
fn the_test_tells_its_answer_and_goes_into_the_report(cx: &mut TestAppContext) {
    let (fake, mut vcx, _) = page(cx);
    assert!(!shows(&mut vcx, "diag-answer"));
    *fake.steps.borrow_mut() = all_steps();
    click(&mut vcx, "diag-start");
    assert_eq!(*fake.tests.borrow(), [(Some(session()), true)]);
    assert!(shows(&mut vcx, "diag-answer"));
    assert!(shows(&mut vcx, "diag-detail"), "the failed step's");
    assert!(shows(&mut vcx, "diag-start"), "it can run again");
    assert!(!shows(&mut vcx, "diag-cancel"));
    click(&mut vcx, "diag-step-server");
    click(&mut vcx, "help-copy");
    assert_eq!(copied(&mut vcx), "report with 6 steps");
    // The microphone can be left out of the next one.
    click(&mut vcx, "diag-microphone");
    click(&mut vcx, "diag-start");
    assert_eq!(fake.tests.borrow()[1], (Some(session()), false));
}

#[gpui::test]
fn a_test_ends_when_cancelled_when_the_page_goes_and_by_itself(cx: &mut TestAppContext) {
    let (fake, mut vcx, models) = page(cx);
    fake.test_hold.set(true);
    *fake.steps.borrow_mut() = all_steps()[..2].to_vec();
    click(&mut vcx, "diag-start");
    assert!(shows(&mut vcx, "diag-step-signin"));
    click(&mut vcx, "diag-cancel");
    assert!(shows(&mut vcx, "diag-answer"), "that it was cancelled");
    assert!(!shows(&mut vcx, "diag-step-signin"));

    click(&mut vcx, "diag-start");
    open_tab(&mut vcx, &models, SettingsTab::About);
    open_tab(&mut vcx, &models, SettingsTab::Logs);
    assert!(shows(&mut vcx, "diag-start"));
    assert!(!shows(&mut vcx, "diag-answer"));

    // Edge case: it breaks off, so it does not say "Testing" for ever.
    fake.test_hold.set(false);
    click(&mut vcx, "diag-start");
    assert!(shows(&mut vcx, "diag-start"));
    assert!(shows(&mut vcx, "diag-answer"));
    assert!(!shows(&mut vcx, "diag-detail"));
}

#[gpui::test]
fn the_log_follows_new_lines_and_its_filter(cx: &mut TestAppContext) {
    let (fake, mut vcx, _) = page(cx);
    fake.log.push(line(LogLevel::Info, "connected"));
    fake.log
        .push(line(LogLevel::Warn, "slow reply of 203.0.113.7"));
    assert!(!shows(&mut vcx, "logs-view"));
    click(&mut vcx, "logs-client");
    assert!(shows(&mut vcx, "logs-view"));
    click(&mut vcx, "logs-copy");
    assert_eq!(
        copied(&mut vcx),
        "12:22:11.204 INFO  [net] connected\n12:22:11.204 WARN  [net] slow reply of [ip]"
    );
    // A line that comes while the page shows is there at the next look.
    fake.log.push(line(LogLevel::Warn, "later"));
    vcx.executor().advance_clock(LOOK);
    click(&mut vcx, "settings-show-warn");
    click(&mut vcx, "logs-copy");
    let text = copied(&mut vcx);
    assert!(!text.contains("connected"), "{text}");
    assert!(text.ends_with("[net] later"), "{text}");
    assert_eq!(
        fake.store.get(registry::LOG_SHOW).unwrap().as_text(),
        Some("warn")
    );
    click(&mut vcx, "logs-clear");
    assert!(fake.log.lines().is_empty());
    click(&mut vcx, "logs-copy");
    assert_eq!(copied(&mut vcx), "");
    // More than the log keeps, while a reader looks: old ones go, new come.
    click(&mut vcx, "settings-show-all");
    for i in 0..1_500 {
        fake.log.push(line(LogLevel::Info, &format!("line {i}")));
        if i % 400 == 0 {
            vcx.executor().advance_clock(LOOK);
            vcx.run_until_parked();
        }
    }
    vcx.executor().advance_clock(LOOK);
    click(&mut vcx, "logs-copy");
    let text = copied(&mut vcx);
    assert_eq!(text.lines().count(), 1_000);
    assert!(text.ends_with("line 1499"));
}

#[gpui::test]
fn the_folder_the_voice_state_and_the_switches(cx: &mut TestAppContext) {
    let (fake, mut vcx, _) = page(cx);
    click(&mut vcx, "help-folder");
    assert!(!shows(&mut vcx, "help-folder-failed"));
    fake.no_folder.set(true);
    click(&mut vcx, "help-folder");
    assert!(shows(&mut vcx, "help-folder-failed"));
    click(&mut vcx, "settings-events-off");
    let events = fake.store.get(registry::EVENT_LOG).unwrap();
    assert_eq!(events.as_bool(), Some(false));
    click(&mut vcx, "logs-voice");
    let state = bounds(&mut vcx, "logs-voice-state");
    assert!(state.size.height > px(20.), "{state:?}");
    click(&mut vcx, "logs-client");
    click(&mut vcx, "settings-min_level-debug");
    assert_eq!(
        fake.store.get(registry::LOG_MIN_LEVEL).unwrap().as_text(),
        Some("debug")
    );
}

fn last_run(ending: Ending) -> LastRun {
    LastRun {
        version: "1.0.0".into(),
        started_ms: 1_797_942_000_000,
        seen_ms: 1_797_942_131_204,
        memory_mib: Some(90),
        ending,
        found: vec!["native crash: code=SIGSEGV".into()],
    }
}

/// A desk whose reports count the tests they were given, and how the last
/// run ended.
fn desk(vcx: &mut VisualTestContext, last: LastRun) -> Rc<Cell<usize>> {
    let asked = Rc::new(Cell::new(usize::MAX));
    let seen = Rc::clone(&asked);
    vcx.update(|_, cx| {
        let collect = move |tests: &[StageResult]| {
            seen.set(tests.len());
            ReportParts::default()
        };
        init_support(Rc::new(collect), None, cx);
        let desk = SupportDesk::get(cx).unwrap();
        desk.update(cx, |d, cx| d.found(last, cx));
    });
    asked
}

#[gpui::test]
fn the_page_tells_how_the_last_run_ended_and_saves_a_report(cx: &mut TestAppContext) {
    let (fake, mut vcx, _) = page(cx);
    assert!(!shows(&mut vcx, "help-last-run"));
    let asked = desk(&mut vcx, last_run(Ending::Crashed));
    *fake.steps.borrow_mut() = all_steps();
    click(&mut vcx, "diag-start");
    assert!(shows(&mut vcx, "help-last-run"));
    click(&mut vcx, "help-save");
    assert_eq!(asked.get(), TestStage::ALL.len(), "the test goes into it");
    assert!(vcx.did_prompt_for_new_path());
    // Edge case: a second click while the first still asks where.
    asked.set(0);
    click(&mut vcx, "help-save");
    assert_eq!(asked.get(), 0);
    // The user changes their mind: it can be asked again.
    vcx.simulate_new_path_selection(|_| None);
    click(&mut vcx, "help-save");
    assert_eq!(asked.get(), TestStage::ALL.len());
}

#[gpui::test]
fn the_card_shows_for_a_bad_ending_until_it_is_closed(cx: &mut TestAppContext) {
    let (_, _, mut vcx, models) = open(cx);
    desk(&mut vcx, last_run(Ending::Unknown));
    let build = move |_: &mut _, cx: &mut gpui::App| BadEnding::start(models, cx);
    let mut card = open_window(cx, size(px(800.), px(600.)), build).2;
    assert!(!shows(&mut card, "bad-ending"), "a power cut is no news");
    card.update(|_, cx| {
        let desk = SupportDesk::get(cx).unwrap();
        desk.update(cx, |d, cx| d.found(last_run(Ending::Froze), cx));
    });
    assert!(shows(&mut card, "bad-ending"));
    click(&mut card, "bad-ending-dismiss");
    assert!(!shows(&mut card, "bad-ending"));
}

/// UI-262: the modes of the current client, in its order; what is picked is
/// saved and shows.
#[gpui::test]
fn a_test_mode_for_the_next_shared_screen_is_picked(cx: &mut TestAppContext) {
    let (view, fake, mut vcx, models) = open(cx);
    vcx.simulate_resize(size(px(1280.), px(1300.)));
    open_tab(&mut vcx, &models, SettingsTab::Logs);
    let offered = vcx.update(|_, cx| view.update(cx, |v, cx| v.share_test_items(cx)));
    let labels: Vec<_> = offered.iter().map(|i| i.label().to_owned()).collect();
    assert_eq!(
        labels,
        [
            "Normal (default)",
            "Sharp text, keep resolution",
            "Sharp text, smooth fallback",
            "Sharp text, keep frame rate",
            "Smooth motion, keep resolution",
            "Smooth motion, balanced",
            "Smooth motion, keep frame rate",
        ]
    );
    let saved = || fake.store.text(registry::SHARE_TEST);
    assert_eq!(saved(), "legacy");
    let button = "settings-share_test";
    reveal(&mut vcx, button);
    let normal = bounds(&mut vcx, button).size.width;
    click(&mut vcx, button);
    vcx.simulate_keystrokes("down down enter");
    assert_eq!(saved(), "detail-resolution");
    assert!(ShareTest::from_setting(&saved()).is_some());
    assert!(
        bounds(&mut vcx, button).size.width > normal,
        "a longer label"
    );
}
