//! What the settings pages ask for.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use feat_settings::SettingsActions;
use gpui::{
    AnyView, App, AppContext as _, Context, IntoElement, ParentElement as _, Render, Styled as _,
    TestAppContext, Window, div, px, size,
};
use owncord_app::window::graphics;
use owncord_bridge::{Quit, QuitPhase, QuitSteps, ShutdownPlan};
use owncord_client::connection_test::{StageResult, StageStatus, TestStage};
use owncord_client::logs::{LogLevel, LogLine};
use owncord_client::my_uploads::UploadQuery;
use owncord_client::settings::{SettingValue, registry};
use owncord_client::sounds::{AppSound, Playback, SoundOut};
use owncord_client::test_support::VoiceDirective;
use owncord_client::types::{DeviceId, DeviceInfo, DeviceKind, MicPreview, UserStatus};
use owncord_client::{Consent, DmPrivacy, ExternalChoice, ProfileChanges, platform};
use serde_json::{Value, json};

use crate::rig::{NAME, Rig, uid};

#[derive(Default)]
struct Recorder {
    played: Mutex<Vec<AppSound>>,
    stopped: Mutex<Vec<u64>>,
}

impl SoundOut for Recorder {
    fn play(&self, playback: Playback, _: &str) -> u64 {
        self.played.lock().unwrap().push(playback.sound);
        7
    }
    fn stop(&self, id: u64) {
        self.stopped.lock().unwrap().push(id);
    }
}

fn line(text: &str) -> LogLine {
    LogLine {
        at_ms: 0,
        level: LogLevel::Info,
        part: "test".into(),
        text: text.into(),
    }
}

/// The user's own status, profile, privacy and block list.
#[gpui::test]
fn the_account_pages_change_what_they_name(cx: &mut TestAppContext) {
    let rig = Rig::new(cx, |server| server.set_blocked(&[uid(3), uid(4)]));
    let (settings, here, server) = (&rig.settings, rig.here, &rig.server);
    rig.sends("presence_update", &json!({"status": "dnd"}), |cx| {
        settings.set_status(here, UserStatus::Dnd, cx);
    });
    let changes = ProfileChanges {
        about: Some("hello".into()),
        ..ProfileChanges::default()
    };
    assert_eq!(
        rig.answer(|cx| settings.update_profile(here, changes, cx)),
        Ok(())
    );
    let saved = json!({"username": NAME, "about": "hello"});
    assert_eq!(server.profile_saves(), [saved]);

    let none = DmPrivacy {
        allow_member_dms: false,
        message_requests: true,
    };
    assert_ne!(server.stored_dm_privacy(), none);
    let set = rig.answer(|cx| settings.set_dm_privacy(here, none, cx));
    assert_eq!((set.unwrap(), server.stored_dm_privacy()), (none, none));
    assert_eq!(
        rig.answer(|cx| settings.dm_privacy(here, cx)).unwrap(),
        none
    );

    let blocked = rig.answer(|cx| settings.blocked_users(here, cx)).unwrap();
    assert_eq!(blocked, [uid(3), uid(4)]);
    rig.answer(|cx| settings.unblock(here, uid(3), cx)).unwrap();
    assert_eq!(server.blocked(), [uid(4)]);
}

/// The lists the server keeps over HTTP, and a picture in one of them.
#[gpui::test]
fn the_lists_and_pictures_are_the_sessions(cx: &mut TestAppContext) {
    let rig = Rig::new(cx, |_| {});
    let (settings, here) = (&rig.settings, rig.here);
    let uploads = rig.cx.update(|cx| settings.my_uploads(here, cx)).unwrap();
    const FILES: &str = "GET /api/v1/users/me/uploads?sort=newest&limit=50";
    rig.asks(FILES, &Value::Null, |cx| {
        let list = async move { drop(uploads.list(UploadQuery::default()).await) };
        settings.run(Box::pin(list), cx)
    });
    let standing = rig.cx.update(|cx| settings.standing(here, cx)).unwrap();
    rig.asks("GET /api/v1/users/me/moderation", &Value::Null, |cx| {
        settings.run(Box::pin(async move { drop(standing.history().await) }), cx)
    });

    let redraws = Rc::new(Cell::new(0));
    let count = Rc::clone(&redraws);
    let fetch = rig.client.media_fetch();
    let watching = rig.cx.update(|cx| {
        owncord_services::init_pictures(fetch, cx);
        settings.watch_pictures(Rc::new(move |_| count.set(count.get() + 1)), cx)
    });
    assert!(watching.is_some());
    rig.asks("GET /api/v1/files/f1.webp", &Value::Null, |cx| {
        assert!(
            settings.picture(here, "f1", false, (40, 30), cx).is_none(),
            "loading"
        );
    });
    rig.wait("a redraw", || redraws.get() > 0);
}

#[gpui::test]
fn the_device_pages_reach_the_engine(cx: &mut TestAppContext) {
    let rig = Rig::new(cx, |_| {});
    let settings = &rig.settings;
    assert!(Arc::ptr_eq(&settings.store(), &rig.client.settings()));
    let speaker = DeviceInfo {
        id: DeviceId("speaker".into()),
        name: "Speaker".into(),
        kind: DeviceKind::AudioOutput,
        is_default: true,
        facing: None,
    };
    rig.engine.set_devices(vec![speaker.clone()]);
    assert_eq!(rig.answer(|cx| settings.audio_devices(cx)), [speaker]);
    rig.directs(
        "the meter",
        |_| settings.watch_microphone(),
        |d| matches!(d, VoiceDirective::PreviewMicrophone(MicPreview::Level)),
    );
    assert_eq!(settings.can_share_screens(), rig.call.can_share_screens());
    // Only a phone points its camera at a code.
    assert_eq!(settings.scanner().is_some(), cfg!(target_os = "ios"));
    let (cards, _) = rig.cx.update(|cx| settings.graphics_cards(cx));
    let (same, _) = rig.cx.update(graphics::choices);
    assert_eq!(rig.answer(|_| cards), rig.answer(|_| same));
    assert!(
        rig.cx.update(|cx| settings.voice_keys(cx)).is_none(),
        "none bound"
    );
}

struct Shows(AnyView);

impl Render for Shows {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(self.0.clone())
    }
}

/// The camera opens for the page that shows it.
#[gpui::test]
fn the_camera_check_asks_for_the_camera(cx: &mut TestAppContext) {
    owncord_ui::testing::init(cx);
    let rig = Rig::new(cx, |_| {});
    let stage = rig.client.video().stage();
    assert!(!stage.preview_wanted());
    let _window = owncord_ui::testing::open_window(cx, size(px(400.), px(300.)), |window, cx| {
        let view = rig.settings.camera_preview(window, cx);
        cx.new(|_| Shows(view))
    });
    rig.wait("the camera", || stage.preview_wanted());
}

/// A sound previewed plays once and stops by the id it got.
#[gpui::test]
fn a_preview_plays_and_stops_its_sound(cx: &mut TestAppContext) {
    let rig = Rig::new(cx, |_| {});
    let (settings, out) = (&rig.settings, Arc::new(Recorder::default()));
    let store = rig.client.settings();
    let _follows = rig.cx.update(|cx| {
        owncord_app::alerts::sounds::install(out.clone(), store, Rc::new(|_| true), &rig.models, cx)
    });
    let (id, _) = (rig.cx.update(|cx| settings.play_sound(AppSound::Ring, cx))).unwrap();
    assert_eq!(*out.played.lock().unwrap(), [AppSound::Ring]);
    rig.cx.update(|cx| settings.stop_sound(id, cx));
    assert_eq!(*out.stopped.lock().unwrap(), [7]);
}

/// The buttons that take something back, and the ones that open something.
#[gpui::test]
fn each_reset_clears_its_own(cx: &mut TestAppContext) {
    let rig = Rig::new(cx, |_| {});
    let (settings, profiles) = (&rig.settings, &rig.profiles);
    profiles.remember("s", "s", "me", None, 0).unwrap();
    let auto = Some(ExternalChoice::Auto);
    profiles.set_external_content("s", auto).unwrap();
    rig.cx.update(|cx| {
        owncord_services::init_external_content(Consent::over(Arc::clone(profiles)), cx);
    });
    rig.logs.kept.push(line("one"));
    assert!(Arc::ptr_eq(&settings.log(), &rig.logs.kept));

    assert!(rig.answer(|cx| settings.clear_image_cache(cx)));
    assert_eq!(settings.log().lines().len(), 1, "the images only");
    assert_eq!(profiles.external_content("s"), auto);
    assert!(rig.answer(|cx| settings.clear_logs(cx)));
    assert!(settings.log().lines().is_empty());
    assert_eq!(profiles.external_content("s"), auto);
    rig.cx.update(|cx| settings.reset_external_content(cx));
    assert_eq!(profiles.external_content("s"), None);

    rig.cx.update(|cx| settings.open_notification_settings(cx));
    rig.wait("the system's page", || rig.cx.opened_url().is_some());
    let opened = rig.cx.opened_url();
    assert_eq!(opened.as_deref(), Some(platform::NOTIFICATION_SETTINGS_URL));
    let shown = rig.cx.update(|cx| settings.open_log_folder(cx));
    assert_eq!(shown, platform::can_open_folders());
    assert_eq!(rig.cx.opened_path(), rig.logs.dir.clone().filter(|_| shown));

    assert!(
        rig.answer(|cx| settings.import_offer(cx)).is_empty(),
        "no old client"
    );
    assert!(rig.answer(|cx| settings.import_now(cx)).is_none());
}

/// Clearing everything empties the log, puts the settings back and quits.
#[gpui::test]
fn clearing_all_starts_the_app_again(cx: &mut TestAppContext) {
    let rig = Rig::new(cx, |_| {});
    let (store, font) = (rig.client.settings(), registry::FONT_SIZE);
    let default = store.get(font);
    store.set(font, SettingValue::Int(18)).unwrap();
    rig.logs.kept.push(line("one"));
    rig.cx.update(|cx| {
        let steps = QuitSteps {
            client: Box::new(|_| Box::pin(std::future::ready(()))),
            persist: Box::pin(std::future::ready(())),
            on_hang: Box::new(|| {}),
        };
        Quit::install(cx, ShutdownPlan::default(), steps);
    });
    assert!(rig.answer(|cx| rig.settings.clear_all(cx)));
    assert!(rig.logs.kept.lines().is_empty());
    assert_eq!(store.get(font), default);
    assert!(owncord_app::process::restart::wanted());
    let quitting = rig
        .cx
        .update(|cx| Quit::phase(cx) != Some(QuitPhase::Running));
    assert!(quitting);
}

#[gpui::test]
fn the_microphone_test_plays_until_it_is_dropped(cx: &mut TestAppContext) {
    let rig = Rig::new(cx, |_| {});
    let settings: &Rc<dyn SettingsActions> = &rig.settings;
    let hears = |what| move |d: &VoiceDirective| matches!(d, VoiceDirective::PreviewMicrophone(p) if *p == what);
    let mut test = None;
    rig.directs(
        "the test",
        |_| test = settings.test_microphone(),
        hears(MicPreview::Hear),
    );
    rig.directs("its end", |_| drop(test.take()), hears(MicPreview::Off));
}

/// What Diagnostics & logs shows and copies.
#[gpui::test]
fn the_report_holds_the_test_that_ran(cx: &mut TestAppContext) {
    let rig = Rig::new(cx, |_| {});
    let settings: &Rc<dyn SettingsActions> = &rig.settings;
    let heard = Arc::new(Mutex::new(Vec::<StageResult>::new()));
    let put = Arc::clone(&heard);
    let test = settings.connection_test(
        Some(rig.here),
        false,
        Box::new(move |r| put.lock().unwrap().push(r)),
    );
    rig.answer(|cx: &mut App| settings.run(test, cx));
    let done: Vec<StageResult> = heard.lock().unwrap().clone();
    let of = |stage| done.iter().rfind(|r| r.stage == stage).unwrap().status;
    assert_eq!(of(TestStage::Messages), StageStatus::Passed);
    assert_eq!(of(TestStage::Microphone), StageStatus::NotTested);

    let key = format!("fake/{}", rig.rest.port);
    rig.profiles.remember(&key, &key, NAME, None, 0).unwrap();
    rig.profiles.set_epoch(&key, 2, 0);
    let report: Value = serde_json::from_str(&settings.diagnostics_report(&done)).unwrap();
    assert_eq!(report["app"]["version"], settings.version().as_ref());
    let system = platform::System::read();
    assert_eq!(report["system"]["version"], system.version);
    let servers = report["servers"].as_array().unwrap();
    let epochs: Vec<&Value> = servers.iter().map(|s| &s["protocol_epoch"]).collect();
    assert_eq!(epochs, [&Value::Null, &json!(2)]);
    assert!(servers.iter().all(|s| s["link"] == "connected"));
    let state: Value = serde_json::from_str(&settings.voice_state()).unwrap();
    assert_eq!(report["voice"], state);
    assert!(report.to_string().contains("\"messages\""), "{report}");
    let notices = owncord_client::updater::third_party_notices();
    assert_eq!(settings.third_party_notices(), notices);
}
