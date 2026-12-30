//! The settings search, and the small things around the window: the marks,
//! the scroll to the first hit, the keys, a click outside and the banner's
//! own colour.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

mod common;

use std::rc::Rc;
use std::time::Duration;

use common::fake_updates::Host;
use common::{bounds, click, open, open_now, open_tab};
use feat_settings::pages::{self, BUILT};
use gpui::{
    App, ClipboardItem, Modifiers, Task, TestAppContext, VisualTestContext, point, px, size,
};
use owncord_client::games::{GameStore, ListedProgram, PlayedGame, RunningGame};
use owncord_client::graphics::{CardLuid, GraphicsCard};
use owncord_client::players::{PlayedSong, PlayerStore};
use owncord_services::games::Playground;
use owncord_services::music::{Heard, Jukebox, init_music_with};
use owncord_services::programs::{Seen, set_program_look};
use owncord_services::updates::init_updates;
use owncord_ui::Text;
use owncord_viewmodel::SettingsTab;

fn search(vcx: &mut VisualTestContext, words: &str) {
    vcx.simulate_keystrokes("ctrl-f ctrl-a backspace");
    vcx.simulate_input(words);
    vcx.run_until_parked();
}

/// As [`search`], but pasted: every letter typed draws the whole page again.
fn paste(vcx: &mut VisualTestContext, words: &str) {
    vcx.write_to_clipboard(ClipboardItem::new_string(words.to_owned()));
    vcx.simulate_keystrokes("ctrl-f ctrl-a ctrl-v");
    vcx.run_until_parked();
}

fn hit(vcx: &mut VisualTestContext, text: &str) -> Option<gpui::Bounds<gpui::Pixels>> {
    let name: &'static str = Box::leak(format!("settings-hit-{text}").into_boxed_str());
    vcx.debug_bounds(name)
}

/// Every literal of the text catalog.
#[expect(
    clippy::disallowed_methods,
    reason = "D-442: reads every area file of the text table"
)]
fn catalog() -> Vec<String> {
    let areas = concat!(env!("CARGO_MANIFEST_DIR"), "/../../owncord-ui/src/text");
    let mut files: Vec<_> = std::fs::read_dir(areas)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    files.sort();
    let source: String = files
        .iter()
        .map(|file| std::fs::read_to_string(file).unwrap())
        .collect();
    let code: Vec<_> = source
        .lines()
        .filter(|line| !line.trim_start().starts_with("//"))
        .collect();
    code.join("\n")
        .split('"')
        .skip(1)
        .step_by(2)
        .map(|s| s.replace("\\\"", "\""))
        .collect()
}

/// Notes that read so only in some state: the search may miss them.
const SOMETIMES: &[&str] = &[
    "Ready to test.",
    "Follow your system setting. It is not asking for less motion right now.",
    "Medium is 720p",
    "This build has no release notes. See the releases on GitHub.",
    "No earlier versions are listed.",
    "This build carries no notice list. The released apps do.",
];

/// The index the nav is filtered with and what the pages draw stay the same:
/// a label or note on a page is one the search finds that page by.
#[gpui::test]
fn what_a_page_shows_is_what_the_search_finds_it_by(cx: &mut TestAppContext) {
    let (_, _, mut vcx, models) = open(cx);
    vcx.update(|_, cx| init_updates(Rc::new(Host::default()), cx));
    vcx.simulate_resize(size(px(1400.), px(2400.)));
    let texts = catalog();
    for &tab in BUILT {
        for letter in ["e", "a"] {
            open_tab(&mut vcx, &models, tab);
            search(&mut vcx, letter);
            if open_now(&mut vcx, &models) != Some(tab) {
                continue;
            }
            for text in &texts {
                let upper = text.to_uppercase();
                if hit(&mut vcx, &text).is_some() || hit(&mut vcx, &upper).is_some() {
                    assert!(
                        pages::matches(tab, text) || SOMETIMES.contains(&text.as_str()),
                        "{tab:?} shows {text:?}, which the search does not know"
                    );
                }
            }
        }
    }
}

/// Edge case: this PC cannot share a screen and has no choice of graphics
/// card, and the system does not say whether the app starts by itself. Their
/// rows are not drawn, so the search finds no page by them.
#[gpui::test]
fn settings_this_pc_has_not_are_not_found(cx: &mut TestAppContext) {
    let (view, fake, mut vcx, models) = open(cx);
    let found = |words: &str, tab, vcx: &mut VisualTestContext| {
        search(vcx, words);
        vcx.update(|_, cx| view.read(cx).visible_tabs(cx).contains(&tab))
    };
    let (voice, advanced) = (SettingsTab::VoiceVideo, SettingsTab::Advanced);
    open_tab(&mut vcx, &models, voice);
    assert!(found("frame rate", voice, &mut vcx) && found("launch on", advanced, &mut vcx));
    assert!(!found("gpu", voice, &mut vcx));

    fake.shares_screens.set(false);
    fake.login.set(None);
    vcx.simulate_keystrokes("escape escape");
    vcx.run_until_parked();
    open_tab(&mut vcx, &models, voice);
    for words in ["frame rate", "screen share"] {
        assert!(!found(words, voice, &mut vcx), "{words}");
    }
    assert!(!found("launch on", advanced, &mut vcx));
    assert!(found("headphones", voice, &mut vcx), "the rest is found");
}

struct NoGames;
struct NoMusic;

impl Jukebox for NoMusic {
    fn listen(&self, _: &std::sync::Arc<PlayerStore>, _: &App) -> Task<Heard> {
        Task::ready(None)
    }
    fn share(&self, _: Option<&PlayedSong>) {}
}

impl Playground for NoGames {
    fn find(&self, _: Seen, _: &GameStore, _: &App) -> Task<Option<RunningGame>> {
        Task::ready(None)
    }
    fn programs(&self, _: &App) -> Task<Vec<ListedProgram>> {
        Task::ready(Vec::new())
    }
    fn share(&self, _: Option<&PlayedGame>) {}
}

/// What the search finds `tab` by is marked on that page.
fn every_text_is_marked(tab: SettingsTab, cx: &mut TestAppContext) {
    cx.update(|cx| owncord_services::init_themes(std::sync::Arc::default(), cx));
    let (_, fake, mut vcx, models) = open(cx);
    vcx.update(|_, cx| init_updates(Rc::new(Host::default()), cx));
    vcx.update(|_, cx| {
        set_program_look(|_| Task::ready(None), cx);
        let (games, settings) = (std::sync::Arc::default(), fake.store.clone());
        owncord_services::games::init_games_with(games, settings, &models, Rc::new(NoGames), cx);
        let (players, settings) = (std::sync::Arc::default(), fake.store.clone());
        init_music_with(players, settings, &models, Rc::new(NoMusic), cx);
    });
    vcx.simulate_resize(size(px(1400.), px(2400.)));
    open_tab(&mut vcx, &models, tab);
    for key in pages::page_texts(tab) {
        let text = Text::new(key)
            .arg("version", fake.version.borrow().clone())
            .resolve();
        paste(&mut vcx, &text);
        open_tab(&mut vcx, &models, tab);
        assert!(
            hit(&mut vcx, &text).is_some() || hit(&mut vcx, &text.to_uppercase()).is_some(),
            "{tab:?} does not show {text:?}"
        );
    }
}

/// A test for each page: all in one took a minute.
macro_rules! pages_found_by_their_texts {
    ($($name:ident: $tab:ident,)+) => {
        $(
            #[gpui::test]
            fn $name(cx: &mut TestAppContext) {
                every_text_is_marked(SettingsTab::$tab, cx);
            }
        )+

        #[test]
        fn every_page_is_looked_up() {
            // The rows of Keybinds show only with the whole app's keymap.
            let tested = [SettingsTab::Keybinds, $(SettingsTab::$tab),+];
            let left: Vec<_> = BUILT.iter().filter(|t| !tested.contains(t)).collect();
            assert!(left.is_empty(), "{left:?}");
        }
    };
}

pages_found_by_their_texts! {
    account_is_found_by_its_texts: Account,
    privacy_is_found_by_its_texts: PrivacySafety,
    uploads_are_found_by_their_texts: MyUploads,
    appearance_is_found_by_its_texts: Appearance,
    accessibility_is_found_by_its_texts: Accessibility,
    voice_is_found_by_its_texts: VoiceVideo,
    images_are_found_by_their_texts: TextImages,
    notifications_are_found_by_their_texts: Notifications,
    streamer_mode_is_found_by_its_texts: StreamerMode,
    advanced_is_found_by_its_texts: Advanced,
    logs_are_found_by_their_texts: Logs,
    about_is_found_by_its_texts: About,
}

#[gpui::test]
fn the_search_follows_marks_and_scrolls_to_the_first_hit(cx: &mut TestAppContext) {
    let (_, _, mut vcx, models) = open(cx);
    vcx.simulate_resize(size(px(1100.), px(620.)));
    open_tab(&mut vcx, &models, SettingsTab::About);
    // The open page has no hit, so the first tab that has one shows, and
    // the hit, far down the page, is brought into view.
    search(&mut vcx, "colored names");
    assert_eq!(
        open_now(&mut vcx, &models),
        Some(SettingsTab::Accessibility)
    );
    let text = catalog()
        .into_iter()
        .find(|t| t.to_lowercase().contains("colored names"))
        .unwrap();
    let page = bounds(&mut vcx, "settings-page");
    let found = hit(&mut vcx, &text).unwrap();
    assert!(page.contains(&found.center()), "{found:?} in {page:?}");

    // Words with no hit anywhere leave the page alone.
    search(&mut vcx, "zzz");
    assert_eq!(
        open_now(&mut vcx, &models),
        Some(SettingsTab::Accessibility)
    );
    assert!(hit(&mut vcx, &text).is_none());
}

#[gpui::test]
fn the_search_keys(cx: &mut TestAppContext) {
    let (_, _, mut vcx, models) = open(cx);
    open_tab(&mut vcx, &models, SettingsTab::About);
    search(&mut vcx, "volume");
    // The first Escape clears, the next one closes.
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert!(open_now(&mut vcx, &models).is_some());
    assert!(vcx.debug_bounds("settings-search-clear").is_none());
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert_eq!(open_now(&mut vcx, &models), None);

    // Up picks the last tab found, Down the first; both leave the field, so
    // Escape closes the window.
    open_tab(&mut vcx, &models, SettingsTab::About);
    search(&mut vcx, "the");
    let found: Vec<_> = BUILT
        .iter()
        .copied()
        .filter(|t| pages::matches(*t, "the"))
        .collect();
    vcx.simulate_keystrokes("up");
    vcx.run_until_parked();
    assert_eq!(open_now(&mut vcx, &models), found.last().copied());
    vcx.simulate_keystrokes("ctrl-f down");
    vcx.run_until_parked();
    assert_eq!(open_now(&mut vcx, &models), found.first().copied());
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert_eq!(open_now(&mut vcx, &models), None);

    // The X clears too, and the next visit starts without words.
    open_tab(&mut vcx, &models, SettingsTab::About);
    search(&mut vcx, "about");
    click(&mut vcx, "settings-search-clear");
    bounds(&mut vcx, "settings-tab-keybinds");
    search(&mut vcx, "about");
    click(&mut vcx, "settings-close");
    open_tab(&mut vcx, &models, SettingsTab::About);
    bounds(&mut vcx, "settings-tab-keybinds");
}

/// The dots of the banner say their colour, and the X that it takes it away.
#[gpui::test]
fn a_banner_colour_has_a_name_on_hover(cx: &mut TestAppContext) {
    let (_, _, mut vcx, models) = open(cx);
    open_tab(&mut vcx, &models, SettingsTab::Account);
    common::open_editor(&mut vcx);
    assert!(vcx.debug_bounds("tooltip").is_none());
    for dot in ["settings-banner-none", "settings-banner-6c5fc7"] {
        let at = bounds(&mut vcx, dot).center();
        vcx.simulate_mouse_move(at, None, gpui::Modifiers::none());
        vcx.executor().advance_clock(Duration::from_secs(1));
        vcx.run_until_parked();
        assert!(vcx.debug_bounds("tooltip").is_some(), "{dot}");
        let away = point(px(1.), px(1.));
        vcx.simulate_mouse_move(away, None, gpui::Modifiers::none());
        vcx.executor().advance_clock(Duration::from_secs(1));
        vcx.run_until_parked();
        assert!(vcx.debug_bounds("tooltip").is_none(), "{dot}");
    }
}

/// Edge case: words typed while the profile has unsaved edits mark the
/// page, but never leave it.
#[gpui::test]
fn the_search_does_not_leave_unsaved_edits(cx: &mut TestAppContext) {
    let (_, _, mut vcx, models) = open(cx);
    open_tab(&mut vcx, &models, SettingsTab::Account);
    common::open_editor(&mut vcx);
    click(&mut vcx, "settings-banner-6c5fc7");
    search(&mut vcx, "headphones");
    assert_eq!(open_now(&mut vcx, &models), Some(SettingsTab::Account));
    assert!(vcx.debug_bounds("settings-tab-account").is_none());
    // Enter goes there, and asks first.
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert_eq!(open_now(&mut vcx, &models), Some(SettingsTab::Account));
    bounds(&mut vcx, "settings-unsaved-cancel");
}

#[gpui::test]
fn a_click_beside_the_window_closes_it(cx: &mut TestAppContext) {
    let (_, _, mut vcx, models) = open(cx);
    open_tab(&mut vcx, &models, SettingsTab::About);
    let w = bounds(&mut vcx, "settings-window");
    // Inside, also on nothing.
    let inside = point(w.right() - px(4.), w.bottom() - px(4.));
    vcx.simulate_click(inside, Modifiers::none());
    vcx.run_until_parked();
    assert!(open_now(&mut vcx, &models).is_some());
    // Enter on the window itself is no click.
    vcx.simulate_keystrokes("enter");
    assert!(open_now(&mut vcx, &models).is_some());
    let beside = point(w.left() - px(6.), w.center().y);
    vcx.simulate_click(beside, Modifiers::none());
    vcx.run_until_parked();
    assert_eq!(open_now(&mut vcx, &models), None);
}

#[gpui::test]
fn the_banner_takes_any_colour(cx: &mut TestAppContext) {
    let (view, _, mut vcx, models) = open(cx);
    open_tab(&mut vcx, &models, SettingsTab::Account);
    common::open_editor(&mut vcx);
    let banner = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| view.read(cx).profile(cx).current(cx).banner_color)
    };
    let field = bounds(&mut vcx, "settings-banner-hex");
    let text = point(field.right() - px(20.), field.center().y);
    vcx.simulate_click(text, Modifiers::none());
    vcx.simulate_keystrokes("ctrl-a backspace");
    vcx.simulate_input("12ab");
    let before = banner(&mut vcx);
    vcx.simulate_input("EF");
    vcx.run_until_parked();
    assert_ne!(before.as_deref(), Some("#12abef"));
    assert_eq!(banner(&mut vcx).as_deref(), Some("#12abef"));

    // The sliders mix one, and keep the hue through grey.
    click(&mut vcx, "settings-banner-hex-mix");
    let slide = |vcx: &mut VisualTestContext, name, part: f32| {
        let b = bounds(vcx, name);
        let at = point(b.left() + b.size.width * part, b.center().y);
        vcx.simulate_click(at, Modifiers::none());
        vcx.run_until_parked();
    };
    slide(&mut vcx, "settings-banner-hex-slider-1", 0.);
    let grey = banner(&mut vcx).unwrap();
    let part = |color: &str, at: usize| color.get(at..at + 2).unwrap().to_owned();
    assert_eq!(part(&grey, 1), part(&grey, 3));
    assert_eq!(part(&grey, 3), part(&grey, 5));
    slide(&mut vcx, "settings-banner-hex-slider-1", 0.99);
    let blue = banner(&mut vcx).unwrap();
    assert!(part(&blue, 5) > part(&blue, 1), "{blue}");

    // A swatch and the field follow each other; none empties it.
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert!(open_now(&mut vcx, &models).is_some(), "only the sliders go");
    click(&mut vcx, "settings-banner-none");
    assert_eq!(banner(&mut vcx), None);
}

/// The row is there only where the computer offers a choice of cards.
#[gpui::test]
fn the_graphics_card_row_is_found_by_what_it_is_about(cx: &mut TestAppContext) {
    let (_, fake, mut vcx, models) = open(cx);
    let card = GraphicsCard {
        id: "a".into(),
        name: "Fast card".into(),
        luid: CardLuid { high: 0, low: 1 },
    };
    *fake.cards.borrow_mut() = (vec![card], None);
    vcx.simulate_resize(size(px(1400.), px(2400.)));
    open_tab(&mut vcx, &models, SettingsTab::VoiceVideo);
    search(&mut vcx, "gpu");
    assert_eq!(open_now(&mut vcx, &models), Some(SettingsTab::VoiceVideo));
    search(&mut vcx, "graphics card");
    assert!(hit(&mut vcx, "Graphics card for video").is_some());
}

/// A search for a field of the folded profile editor shows the fields.
#[gpui::test]
fn searching_for_a_folded_field_shows_it(cx: &mut TestAppContext) {
    let (_, _, mut vcx, models) = open(cx);
    open_tab(&mut vcx, &models, SettingsTab::Account);
    assert!(vcx.debug_bounds("settings-banner-6c5fc7").is_none());
    search(&mut vcx, "banner col");
    assert!(vcx.debug_bounds("settings-banner-6c5fc7").is_some());
}
