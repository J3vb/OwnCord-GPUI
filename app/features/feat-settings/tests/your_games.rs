//! Advanced > Activity (UI-128): when the running game is looked for and
//! shared, and the user's choices about their games.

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

use common::{Fake, click, open, open_now, open_tab, press, session};
use gpui::{
    App, Entity, ScrollDelta, ScrollEvent, Task, TestAppContext, VisualTestContext, px, size,
};
use owncord_client::SettingValue;
use owncord_client::games::{GameSource, GameStore, ListedProgram, PlayedGame, RunningGame};
use owncord_client::settings::registry;
use owncord_client::types::{
    AttemptId, ConnectionState, DeltaGroup, DeltaKind, Rev, ServerPolicies,
};
use owncord_services::games::{Playground, init_games_with};
use owncord_services::programs::{LOOK_EVERY, Seen, set_program_look};
use owncord_viewmodel::{SettingsTab, ViewModels};

/// A computer where a test starts and ends games, and what the servers heard.
#[derive(Default)]
struct Computer {
    runs: RefCell<Option<&'static str>>,
    looks: Cell<u32>,
    /// Programs that run besides the two of [`Fakes::programs`].
    more: Cell<usize>,
    told: RefCell<Vec<Option<String>>>,
}

struct Fakes(Rc<Computer>);

impl Playground for Fakes {
    fn find(&self, _: Seen, _: &GameStore, _: &App) -> Task<Option<RunningGame>> {
        self.0.looks.set(self.0.looks.get() + 1);
        Task::ready(self.0.runs.borrow().map(|name| RunningGame {
            name: name.into(),
            source: GameSource::Steam,
            started_at_ms: 1,
        }))
    }

    fn programs(&self, _: &App) -> Task<Vec<ListedProgram>> {
        let program = |name: &str| ListedProgram {
            name: name.into(),
            path: format!("/opt/{name}/{name}"),
        };
        let more = (0..self.0.more.get()).map(|n| program(&format!("tool-{n}")));
        let mut programs = vec![program("editor"), program("tetris")];
        programs.extend(more);
        Task::ready(programs)
    }

    fn share(&self, game: Option<&PlayedGame>) {
        self.0.told.borrow_mut().push(game.map(|g| g.name.clone()));
    }
}

struct Page {
    computer: Rc<Computer>,
    games: Arc<GameStore>,
    fake: Rc<Fake>,
    models: Entity<ViewModels>,
}

impl Page {
    /// The Advanced page, connected to a server that shows games or not.
    fn open(shows: bool, cx: &mut TestAppContext) -> (Self, VisualTestContext) {
        let (_, fake, mut vcx, models) = open(cx);
        vcx.simulate_resize(size(px(1280.), px(1800.)));
        let page = Self {
            computer: Rc::default(),
            games: Arc::default(),
            fake,
            models,
        };
        page.server(shows, &mut vcx);
        vcx.update(|_, cx| {
            page.models.read(cx).servers.clone().update(cx, |s, _| {
                let state = ConnectionState::Connected {
                    attempt: AttemptId(1),
                    restart_at: None,
                };
                s.set_state(session(), &state);
            });
            set_program_look(|_| Task::ready(None), cx);
            init_games_with(
                Arc::clone(&page.games),
                Arc::clone(&page.fake.store),
                &page.models,
                Rc::new(Fakes(Rc::clone(&page.computer))),
                cx,
            );
        });
        open_tab(&mut vcx, &page.models, SettingsTab::Advanced);
        (page, vcx)
    }

    fn server(&self, shows: bool, vcx: &mut VisualTestContext) {
        let mut policies = ServerPolicies::default();
        policies.game_activity = Some(shows);
        let kind = DeltaKind::PoliciesChanged {
            policies: Arc::new(policies),
        };
        self.models.update(vcx, |m, cx| {
            let rev = Rev(if shows { 9 } else { 10 });
            m.apply_group(DeltaGroup::new(session(), rev, vec![kind]), cx);
        });
        vcx.run_until_parked();
    }

    /// The next look answers `game`.
    fn play(&self, game: Option<&'static str>, vcx: &mut VisualTestContext) {
        *self.computer.runs.borrow_mut() = game;
        vcx.executor().advance_clock(LOOK_EVERY);
        vcx.run_until_parked();
    }

    fn told(&self) -> Option<String> {
        self.computer.told.borrow().last().cloned().unwrap()
    }
}

fn shows(vcx: &mut VisualTestContext, name: &'static str) -> bool {
    vcx.run_until_parked();
    vcx.debug_bounds(name).is_some()
}

#[gpui::test]
fn the_running_game_is_shared_until_the_switch_goes_off(cx: &mut TestAppContext) {
    let (page, mut vcx) = Page::open(true, cx);
    assert!(shows(&mut vcx, "game-none"));
    page.play(Some("Hades"), &mut vcx);
    assert!(shows(&mut vcx, "game-playing"));
    assert_eq!(page.told().as_deref(), Some("Hades"));

    click(&mut vcx, "settings-share_game-off");
    assert_eq!(page.told(), None, "taken back at once");
    assert!(!shows(&mut vcx, "game-playing") && !shows(&mut vcx, "game-none"));
    let looks = page.computer.looks.get();
    page.play(Some("Hades"), &mut vcx);
    assert_eq!(page.computer.looks.get(), looks, "off looks at nothing");

    click(&mut vcx, "settings-share_game-on");
    assert_eq!(page.told().as_deref(), Some("Hades"), "without a wait");
}

/// Edge case: the server's switch goes off and on while a game runs.
#[gpui::test]
fn a_server_that_shows_no_games_ends_the_looking(cx: &mut TestAppContext) {
    let (page, mut vcx) = Page::open(true, cx);
    page.play(Some("Hades"), &mut vcx);
    page.server(false, &mut vcx);
    assert_eq!(page.told(), None);
    assert!(shows(&mut vcx, "game-server-off"));
    let looks = page.computer.looks.get();
    page.play(Some("Hades"), &mut vcx);
    assert_eq!(page.computer.looks.get(), looks);
}

#[gpui::test]
fn a_game_is_renamed_and_hidden(cx: &mut TestAppContext) {
    let (page, mut vcx) = Page::open(true, cx);
    page.play(Some("Hades"), &mut vcx);
    click(&mut vcx, "game-rename-Hades");
    vcx.simulate_input("Homework");
    press(&mut vcx, "enter");
    assert_eq!(page.told().as_deref(), Some("Homework"), "at once");

    // Escape leaves the name and the window as they were.
    click(&mut vcx, "game-rename-Hades");
    vcx.simulate_input("Other");
    press(&mut vcx, "escape");
    assert_eq!(page.games.shown("Hades"), "Homework");
    assert_eq!(
        open_now(&mut vcx, &page.models),
        Some(SettingsTab::Advanced)
    );

    click(&mut vcx, "settings-game-Hades-off");
    assert_eq!(page.told(), None);
    assert!(page.games.rows()[0].hidden, "still in the list");
    page.fake
        .store
        .set(registry::SHARE_GAME, SettingValue::Bool(false))
        .unwrap();
}

/// Edge case: a name that is too long is not taken, and the one before stays.
#[gpui::test]
fn a_name_that_is_too_long_says_so(cx: &mut TestAppContext) {
    let (page, mut vcx) = Page::open(true, cx);
    page.play(Some("Hades"), &mut vcx);
    assert!(page.games.rename("Hades", "Homework"));
    click(&mut vcx, "game-rename-Hades");
    vcx.simulate_input(&"x".repeat(129));
    press(&mut vcx, "enter");
    assert!(shows(&mut vcx, "game-problem") && shows(&mut vcx, "game-rename"));
    assert_eq!(page.games.shown("Hades"), "Homework");
    press(&mut vcx, "backspace");
    assert!(!shows(&mut vcx, "game-problem"));
    press(&mut vcx, "enter");
    assert_eq!(page.games.shown("Hades"), "x".repeat(128));
}

#[gpui::test]
fn a_running_program_is_added_under_a_name(cx: &mut TestAppContext) {
    let (page, mut vcx) = Page::open(true, cx);
    click(&mut vcx, "game-add");
    vcx.simulate_input("TETR");
    assert!(!shows(&mut vcx, "game-program-1"), "one is left");
    click(&mut vcx, "game-program-0");
    vcx.simulate_keystrokes("ctrl-a backspace");
    press(&mut vcx, "enter");
    assert!(shows(&mut vcx, "game-problem"), "a name is needed");
    vcx.simulate_input("Tetris");
    assert!(!shows(&mut vcx, "game-problem"));
    click(&mut vcx, "game-add-now");
    let rows = page.games.rows();
    assert_eq!(rows[0].game, "Tetris");
    assert_eq!(rows[0].path.as_deref(), Some("/opt/tetris/tetris"));
    click(&mut vcx, "game-remove-Tetris");
    assert!(page.games.rows().is_empty());
}

/// Many running programs: the rows in view are built, the wheel gets to the
/// last one, and the filter still finds any.
#[gpui::test]
fn many_programs_build_the_rows_in_view(cx: &mut TestAppContext) {
    let (page, mut vcx) = Page::open(true, cx);
    page.computer.more.set(198);
    click(&mut vcx, "game-add");
    let built = |vcx: &mut VisualTestContext| {
        let rows = (0..200).filter(|n| shows(vcx, format!("game-program-{n}").leak()));
        rows.collect::<Vec<_>>()
    };
    let rows = built(&mut vcx);
    assert!((5..30).contains(&rows.len()), "{rows:?}");
    for _ in 0..70 {
        // The page scrolls too, so the box moves.
        let rows = built(&mut vcx);
        let row = format!("game-program-{}", rows[rows.len() / 2]);
        let position = vcx.debug_bounds(row.leak()).unwrap().center();
        vcx.simulate_event(ScrollEvent {
            position,
            delta: ScrollDelta::Pixels(gpui::point(px(0.), px(-150.))),
            ..ScrollEvent::default()
        });
    }
    let rows = built(&mut vcx);
    assert!(rows.contains(&199) && rows.len() < 30, "{rows:?}");
    click(&mut vcx, "game-filter");
    vcx.simulate_input("tool-150");
    assert_eq!(built(&mut vcx), [0]);
    click(&mut vcx, "game-program-0");
    assert!(shows(&mut vcx, "game-name"));
}
