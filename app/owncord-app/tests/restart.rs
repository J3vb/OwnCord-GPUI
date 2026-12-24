//! Clear all cache & restart (D-186): the app starts again only when it
//! really quits. One test, because the wish is one per process.

#![allow(
    clippy::unwrap_used,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use feat_settings::KeptSecret;
use feat_settings::kept_secret::{SecretKind, keep};
use gpui::{App, Task, TestAppContext};
use owncord_app::process::restart;
use owncord_bridge::{Quit, QuitPhase, QuitSteps, RuntimeSlot, ShutdownPlan, Tokio};
use owncord_client::settings::{SettingValue, SettingsStore, registry};

// Edge case: a recovery secret nobody saved yet stops it before anything is
// cleared, and a clear that failed changes no setting.
#[gpui::test]
fn it_restarts_only_after_a_full_clear(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let slot = RuntimeSlot::build().unwrap();
    let store = Arc::new(SettingsStore::new());
    let size = SettingValue::Int(18);
    store.set(registry::FONT_SIZE, size.clone()).unwrap();
    let light = SettingValue::Text("light".into());
    store.set(registry::THEME, light.clone()).unwrap();
    // Somebody with push to talk who does not want updates looked for.
    let kept = [
        (
            registry::INPUT_MODE,
            SettingValue::Text(registry::PUSH_TO_TALK.into()),
        ),
        (registry::PUSH_TO_TALK_KEY, SettingValue::Int(119)),
        (registry::PUSH_TO_TALK_RELEASE_MS, SettingValue::Int(400)),
        (registry::UPDATE_CHECKS, SettingValue::Bool(false)),
        (registry::UPDATE_NOTICE, SettingValue::Bool(true)),
    ];
    store.set_many(&kept).unwrap();
    let clears = Rc::new(Cell::new(0));
    // Drops the caller's task at once, as a closed window does, unless asked
    // for its answer.
    let run = |works: bool, cx: &mut TestAppContext| {
        let count = Rc::clone(&clears);
        let clear = move |_: &mut App| {
            count.set(count.get() + 1);
            Task::ready(works)
        };
        cx.update(|cx| restart::clear_and_restart(Arc::clone(&store), clear, cx))
    };
    let _shelf = cx.update(|cx| {
        Tokio::init(cx, slot);
        let steps = QuitSteps {
            client: Box::new(|_| Box::pin(std::future::ready(()))),
            persist: Box::pin(std::future::ready(())),
            on_hang: Box::new(|| {}),
        };
        Quit::install(cx, ShutdownPlan::default(), steps);
        let shelf = KeptSecret::install(cx);
        keep(SecretKind::Kit, "nora".into(), "kit".into(), cx);
        shelf
    });

    let held = run(true, cx);
    cx.run_until_parked();
    assert!(!cx.foreground_executor().block_test(held));
    assert_eq!(clears.get(), 0);

    let failed = run(false, cx);
    cx.run_until_parked();
    assert!(!cx.foreground_executor().block_test(failed));
    assert_eq!(clears.get(), 1);
    assert_eq!(store.get(registry::FONT_SIZE), Some(size));
    assert_eq!(cx.update(|cx| Quit::phase(cx)), Some(QuitPhase::Running));
    assert!(!restart::wanted());

    drop(run(true, cx));
    cx.run_until_parked();
    assert_eq!(store.get(registry::FONT_SIZE), Some(SettingValue::Int(16)));
    assert_eq!(store.get(registry::THEME), Some(light));
    for (key, value) in kept {
        assert_eq!(store.get(key), Some(value), "{key}");
    }
    assert_ne!(cx.update(|cx| Quit::phase(cx)), Some(QuitPhase::Running));
    assert!(restart::wanted());
}
