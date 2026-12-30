//! Advanced > Activity (UI-235): when the song that plays is looked for and
//! shared, and the user's choices about their players.

#![cfg(any(windows, target_os = "linux"))]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

mod common;

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use common::shares::{drawn, open_connected, server_shows};
use common::{click, open_tab};
use gpui::{App, Entity, Task, TestAppContext, VisualTestContext};
use owncord_client::players::{PlayedSong, PlayerStore, Song};
use owncord_client::settings::registry;
use owncord_client::{SettingValue, SettingsStore};
use owncord_services::music::{Heard, Jukebox, LISTEN_EVERY, init_music_with};
use owncord_viewmodel::{SettingsTab, ViewModels};

/// How long a slow look takes.
const SLOW: Duration = Duration::from_secs(3);

/// A computer where a test plays songs, and what the servers heard.
#[derive(Default)]
struct Computer {
    /// Player and title; `None` when the system does not say.
    plays: RefCell<Option<Vec<(&'static str, &'static str)>>>,
    slow: Cell<bool>,
    /// The switch goes off in the moment that a slow look answers.
    off_with: RefCell<Option<Arc<SettingsStore>>>,
    looks: Cell<u32>,
    told: RefCell<Vec<Option<String>>>,
}

struct Fakes(Rc<Computer>);

impl Jukebox for Fakes {
    fn listen(&self, players: &Arc<PlayerStore>, cx: &App) -> Task<Heard> {
        self.0.looks.set(self.0.looks.get() + 1);
        let plays = self.0.plays.borrow().clone();
        let heard = plays.map(|songs| {
            let first = songs.into_iter().find(|(id, _)| !players.is_hidden(id));
            first.map(|(player, title)| Song {
                player_id: player.into(),
                player: player.to_uppercase(),
                title: title.into(),
                artist: "Band".into(),
                position_ms: 0,
                duration_ms: 0,
            })
        });
        if !self.0.slow.get() {
            return Task::ready(heard);
        }
        let answer = cx.background_executor().timer(SLOW);
        if let Some(store) = self.0.off_with.borrow().clone() {
            let answers = cx.background_executor().timer(SLOW);
            let off = async move {
                answers.await;
                let off = SettingValue::Bool(false);
                store.set(registry::SHARE_MUSIC, off).unwrap();
            };
            cx.background_executor().spawn(off).detach();
        }
        cx.background_executor().spawn(async move {
            answer.await;
            heard
        })
    }

    fn share(&self, song: Option<&PlayedSong>) {
        let off = self.0.off_with.borrow();
        let on = (off.as_ref()).is_none_or(|store| store.bool(registry::SHARE_MUSIC));
        assert!(on || song.is_none(), "shared after off");
        self.0.told.borrow_mut().push(song.map(|s| s.title.clone()));
    }
}

struct Page {
    computer: Rc<Computer>,
    store: Arc<SettingsStore>,
    models: Entity<ViewModels>,
}

impl Page {
    /// The Advanced page, connected to a server that shows songs, while `vlc`
    /// plays One and `tidal` Two.
    fn open(cx: &mut TestAppContext) -> (Self, VisualTestContext) {
        let (fake, mut vcx, models) = open_connected(true, cx);
        let computer = Rc::new(Computer::default());
        *computer.plays.borrow_mut() = Some(vec![("vlc", "One"), ("tidal", "Two")]);
        vcx.update(|_, cx| {
            let fakes = Rc::new(Fakes(Rc::clone(&computer)));
            init_music_with(Arc::default(), fake.store.clone(), &models, fakes, cx);
        });
        open_tab(&mut vcx, &models, SettingsTab::Advanced);
        let store = fake.store.clone();
        (
            Self {
                computer,
                store,
                models,
            },
            vcx,
        )
    }

    /// The next look hears `plays`.
    fn play(&self, plays: Option<Vec<(&'static str, &'static str)>>, vcx: &mut VisualTestContext) {
        *self.computer.plays.borrow_mut() = plays;
        wait(LISTEN_EVERY, vcx);
    }

    fn told(&self) -> Option<String> {
        self.computer.told.borrow().last().cloned().unwrap()
    }
}

fn wait(time: Duration, vcx: &mut VisualTestContext) {
    vcx.executor().advance_clock(time);
    vcx.run_until_parked();
}

#[gpui::test]
fn the_song_is_shared_until_the_switch_goes_off(cx: &mut TestAppContext) {
    let (page, mut vcx) = Page::open(cx);
    assert!(drawn(&mut vcx, "music-playing"));
    assert_eq!(page.told().as_deref(), Some("One"));
    page.play(Some(Vec::new()), &mut vcx);
    assert!(drawn(&mut vcx, "music-none"));
    assert_eq!(page.told(), None);
    page.play(Some(vec![("vlc", "Three")]), &mut vcx);

    click(&mut vcx, "settings-share_music-off");
    assert_eq!(page.told(), None, "taken back at once");
    assert!(!drawn(&mut vcx, "music-playing") && !drawn(&mut vcx, "music-none"));
    let looks = page.computer.looks.get();
    wait(LISTEN_EVERY * 2, &mut vcx);
    assert_eq!(page.computer.looks.get(), looks, "off asks nothing");
    click(&mut vcx, "settings-share_music-on");
    assert_eq!(page.told().as_deref(), Some("Three"), "without a wait");

    server_shows(&page.models, false, &mut vcx);
    assert_eq!(page.told(), None);
    assert!(drawn(&mut vcx, "music-server-off"));
    let looks = page.computer.looks.get();
    wait(LISTEN_EVERY * 2, &mut vcx);
    assert_eq!(page.computer.looks.get(), looks);
}

/// Edge case: the system does not say what plays. The song stays, and a player
/// the user hides meanwhile is taken back all the same.
#[gpui::test]
fn not_known_is_not_silence(cx: &mut TestAppContext) {
    let (page, mut vcx) = Page::open(cx);
    let told = page.computer.told.borrow().len();
    page.play(None, &mut vcx);
    assert!(drawn(&mut vcx, "music-playing"));
    assert_eq!(page.computer.told.borrow().len(), told, "nothing is told");
    click(&mut vcx, "settings-player-vlc-off");
    assert_eq!(page.told(), None);
    assert!(drawn(&mut vcx, "music-none"));
}

/// Edge case: a player is hidden while a look that heard it is under way. That
/// answer is dropped, and the next player's song goes out.
#[gpui::test]
fn a_player_hidden_during_a_look_is_not_shared(cx: &mut TestAppContext) {
    let (page, mut vcx) = Page::open(cx);
    page.computer.slow.set(true);
    page.play(Some(vec![("vlc", "New"), ("tidal", "Two")]), &mut vcx);
    let looks = page.computer.looks.get();
    click(&mut vcx, "settings-player-vlc-off");
    assert_eq!(page.computer.looks.get(), looks + 1, "looks again at once");
    assert_eq!(page.told(), None, "taken back before the look answers");
    wait(SLOW, &mut vcx);
    assert_eq!(page.told().as_deref(), Some("Two"));
    let new = Some("New".to_owned());
    assert!(!page.computer.told.borrow().contains(&new));

    click(&mut vcx, "settings-player-vlc-on");
    wait(SLOW, &mut vcx);
    assert_eq!(page.told(), new);
}

/// Edge case: the switch goes off in the moment that a look answers. Whichever
/// is told first, nothing is shared once the switch is off.
#[gpui::test(iterations = 20)]
fn an_answer_after_off_is_not_shared(cx: &mut TestAppContext) {
    let (page, mut vcx) = Page::open(cx);
    page.computer.slow.set(true);
    *page.computer.off_with.borrow_mut() = Some(Arc::clone(&page.store));
    page.play(Some(vec![("vlc", "New")]), &mut vcx);
    wait(SLOW, &mut vcx);
    assert_eq!(page.told(), None);
}
