//! The running game (UI-128, UI-166): looks for it now and then
//! ([`crate::programs`]) while the user shares it and a server that is
//! connected shows games, and hands it to every server. The settings page
//! shows what was found and holds the user's choices.
//!
//! After J3vb/OwnCord (AGPL-3.0) `Client/src/lib/presence/gameActivity.ts`:
//! off means that nothing is looked at and nothing is sent.

use std::rc::Rc;
use std::sync::Arc;

use gpui::{App, AppContext as _, Context, Entity, Global, Task};
use owncord_client::games::{
    GameLook, GameStore, ListedProgram, PlayedGame, RunningGame, SEES_GAMES, programs_to_pick,
};
use owncord_client::settings::registry;
use owncord_client::{ClientHandle, SettingGroup, SettingsStore};
use owncord_viewmodel::{ConnectionBadge, ViewModels};

use crate::programs::{ProgramWatch, Seen, watch_programs};

/// The computer and the servers: the real ones, or a fake in tests.
pub trait Playground: 'static {
    /// The game among the programs that a look saw.
    fn find(&self, seen: Seen, games: &GameStore, cx: &App) -> Task<Option<RunningGame>>;
    /// The programs that run now.
    fn programs(&self, cx: &App) -> Task<Vec<ListedProgram>>;
    /// Tells every server.
    fn share(&self, game: Option<&PlayedGame>);
}

struct Computer(ClientHandle, GameLook);

impl Playground for Computer {
    fn find(&self, seen: Seen, games: &GameStore, cx: &App) -> Task<Option<RunningGame>> {
        let (look, choices) = (self.1.clone(), games.for_look());
        cx.background_executor()
            .spawn(async move { look.find(&seen?, &choices) })
    }

    fn programs(&self, cx: &App) -> Task<Vec<ListedProgram>> {
        cx.background_executor().spawn(async { programs_to_pick() })
    }

    fn share(&self, game: Option<&PlayedGame>) {
        self.0.share_game(game);
    }
}

/// What the settings page says about now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GameNow {
    /// The user shares no game, or no server is connected.
    Off,
    /// No connected server shows games.
    ServerOff,
    /// No game runs.
    Nothing,
    /// This one, as others see it.
    Playing(String),
}

/// The game shared from this computer.
pub struct GameDesk {
    store: Arc<GameStore>,
    settings: Arc<SettingsStore>,
    models: Entity<ViewModels>,
    playground: Rc<dyn Playground>,
    /// Looks now and then, while the game is shared.
    looking: Option<ProgramWatch>,
    /// What the last look found; `None` before the first.
    found: Option<Option<PlayedGame>>,
    _changes: [Task<()>; 2],
}

struct GlobalDesk(Entity<GameDesk>);

impl Global for GlobalDesk {}

/// Starts it. Does nothing where games cannot be found.
pub fn init_games(
    store: Arc<GameStore>,
    handle: &ClientHandle,
    models: &Entity<ViewModels>,
    cx: &mut App,
) {
    if SEES_GAMES {
        let computer = Rc::new(Computer(handle.clone(), GameLook::default()));
        init_games_with(store, handle.settings(), models, computer, cx);
    }
}

/// [`init_games`] over `playground` (tests).
pub fn init_games_with(
    store: Arc<GameStore>,
    settings: Arc<SettingsStore>,
    models: &Entity<ViewModels>,
    playground: Rc<dyn Playground>,
    cx: &mut App,
) {
    let desk = cx.new(|cx: &mut Context<GameDesk>| {
        let mut choices = store.subscribe();
        let mut switch = settings.subscribe(SettingGroup::App);
        let changes = [
            cx.spawn(async move |this, cx| {
                while choices.changed().await.is_ok() {
                    // The look under way does not know the new choices.
                    let told = this.update(cx, |this: &mut GameDesk, cx| {
                        this.looking = None;
                        this.follow(cx);
                    });
                    if told.is_err() {
                        return;
                    }
                }
            }),
            cx.spawn(async move |this, cx| {
                while switch.changed().await.is_ok() {
                    if this.update(cx, |this, cx| this.follow(cx)).is_err() {
                        return;
                    }
                }
            }),
        ];
        let servers = models.read(cx).servers.clone();
        cx.observe(&servers, |this, _, cx| this.follow(cx)).detach();
        let mut desk = GameDesk {
            store,
            settings,
            models: models.clone(),
            playground,
            looking: None,
            found: None,
            _changes: changes,
        };
        desk.follow(cx);
        desk
    });
    cx.set_global(GlobalDesk(desk));
}

impl GameDesk {
    /// The app's; `None` where games cannot be found.
    #[must_use]
    pub fn get(cx: &App) -> Option<Entity<Self>> {
        cx.try_global::<GlobalDesk>().map(|d| d.0.clone())
    }

    /// The user's choices.
    #[must_use]
    pub fn store(&self) -> &Arc<GameStore> {
        &self.store
    }

    /// The programs that run now.
    pub fn programs(&self, cx: &App) -> Task<Vec<ListedProgram>> {
        self.playground.programs(cx)
    }

    /// What the settings page says; `None` while the first look is under way.
    #[must_use]
    pub fn now(&self, cx: &App) -> Option<GameNow> {
        if self.looking.is_none() {
            let off = self.shares() && self.servers_show(cx) == Some(false);
            return Some(if off {
                GameNow::ServerOff
            } else {
                GameNow::Off
            });
        }
        let found = self.found.as_ref()?;
        Some(match found {
            Some(game) => GameNow::Playing(game.name.clone()),
            None => GameNow::Nothing,
        })
    }

    fn shares(&self) -> bool {
        self.settings.bool(registry::SHARE_GAME)
    }

    /// Whether a connected server shows games; `None` with none connected.
    fn servers_show(&self, cx: &App) -> Option<bool> {
        let models = self.models.read(cx);
        models
            .servers
            .read(cx)
            .entries()
            .iter()
            .filter(|e| e.badge == ConnectionBadge::Connected)
            .filter_map(|e| e.session)
            .map(|s| models.policies(s).shows_games())
            .reduce(|a, b| a || b)
    }

    /// Starts or stops looking.
    fn follow(&mut self, cx: &mut Context<Self>) {
        let on = self.shares() && self.servers_show(cx) == Some(true);
        if on == self.looking.is_some() {
            return;
        }
        cx.notify();
        if on {
            // A choice of the user just now: what was shared stays until the
            // new look answers.
            self.looking = Some(Self::keep_looking(cx));
        } else {
            // This drops an answer that is still on its way too.
            self.looking = None;
            self.found = None;
            self.playground.share(None);
        }
    }

    fn keep_looking(cx: &mut Context<Self>) -> ProgramWatch {
        let this = cx.weak_entity();
        let answer = move |seen: Seen, cx: &mut App| {
            let this = this.clone();
            let look = this.update(cx, |this, cx| this.playground.find(seen, &this.store, cx));
            cx.spawn(async move |cx| {
                let Ok(look) = look else { return };
                let found = look.await;
                this.update(cx, |this, cx| {
                    let game = found.and_then(|found| this.store.to_share(&found));
                    // Every time: a server that refused it for now, or that
                    // just connected, gets it with the next look.
                    this.playground.share(game.as_ref());
                    if this.found.as_ref() != Some(&game) {
                        this.found = Some(game);
                        cx.notify();
                    }
                })
                .ok();
            })
        };
        watch_programs(answer, cx)
    }
}
