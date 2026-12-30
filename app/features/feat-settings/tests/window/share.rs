//! The screen share part of Voice & video.

use super::*;

/// UI-161: what the share picker starts with.
#[gpui::test]
fn the_screen_share_choices_are_saved(cx: &mut TestAppContext) {
    let (_view, fake, mut vcx, models) = open(cx);
    open_tab(&mut vcx, &models, SettingsTab::VoiceVideo);
    for (key, button, word) in [
        (registry::SHARE_MODE, "settings-share_mode-motion", "motion"),
        (
            registry::SHARE_QUALITY,
            "settings-share_quality-source",
            "source",
        ),
        (registry::SHARE_FPS, "settings-share_fps-60", "60"),
    ] {
        click(&mut vcx, button);
        let value = fake.store.get(key).unwrap();
        assert_eq!(value.as_text(), Some(word));
    }
    let on = |key| fake.store.get(key).and_then(|v| v.as_bool());
    click(&mut vcx, "settings-share_cursor-off");
    click(&mut vcx, "settings-share_copy-on");
    assert_eq!(on(registry::SHARE_CURSOR), Some(false));
    assert_eq!(on(registry::SHARE_COPY), Some(true));

    // Only Windows has a picker of its own that the user can want.
    let row = "settings-share_windows_picker-on";
    assert_eq!(vcx.debug_bounds(row).is_some(), cfg!(windows));
}

/// Another mode brings the rate that goes with it; the same one pressed
/// again leaves the rate.
#[gpui::test]
fn another_share_mode_brings_its_rate(cx: &mut TestAppContext) {
    let (_view, fake, mut vcx, models) = open(cx);
    open_tab(&mut vcx, &models, SettingsTab::VoiceVideo);
    for (button, rate) in [
        ("settings-share_mode-motion", "60"),
        ("settings-share_fps-15", "15"),
        ("settings-share_mode-motion", "15"),
        ("settings-share_mode-detail", "30"),
    ] {
        click(&mut vcx, button);
        let value = fake.store.get(registry::SHARE_FPS).unwrap();
        assert_eq!(value.as_text(), Some(rate), "{button}");
    }
}

/// UI-73: the graphics card shows only where there is a choice (Windows);
/// the page says so when the picked one is not in use.
#[gpui::test]
fn a_graphics_card_is_picked_where_there_is_one(cx: &mut TestAppContext) {
    let (view, fake, mut vcx, models) = open(cx);
    let row = "settings-graphics-card";
    open_tab(&mut vcx, &models, SettingsTab::VoiceVideo);
    assert!(vcx.debug_bounds(row).is_none());

    let card = |id: &str, name: &str| GraphicsCard {
        id: id.into(),
        name: name.into(),
        luid: CardLuid { high: 0, low: 1 },
    };
    let cards = vec![card("a", "Fast card"), card("b", "Small card")];
    *fake.cards.borrow_mut() = (cards, Some(CardProblem::Missing));
    let gone = SettingValue::Text(Arc::from("gone"));
    fake.store.set(registry::GRAPHICS_CARD, gone).unwrap();
    vcx.simulate_keystrokes("escape");
    open_tab(&mut vcx, &models, SettingsTab::VoiceVideo);
    reveal(&mut vcx, row);
    let state = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let v = view.read(cx);
            (v.card_label().to_string(), v.card_note())
        })
    };
    assert_eq!(
        state(&mut vcx),
        ("Auto".into(), owncord_ui::Key::GraphicsCardMissing)
    );

    vcx.update(|_, cx| view.update(cx, |v, cx| v.pick_card("b", cx)));
    assert_eq!(
        state(&mut vcx),
        ("Small card".into(), owncord_ui::Key::GraphicsCardDesc)
    );
    let saved = fake.store.get(registry::GRAPHICS_CARD);
    assert_eq!(saved.as_ref().and_then(|v| v.as_text()), Some("b"));
}
