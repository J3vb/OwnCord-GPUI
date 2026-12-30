//! The song that plays (UI-235): asked of the system every 10 seconds while
//! the user shares it and a server that is connected shows songs, and handed
//! to every server. The settings page shows what was found and holds the
//! user's choices.
//!
//! After J3vb/OwnCord (AGPL-3.0) `Client/src/lib/presence/musicActivity.ts`.

use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui::{App, AppContext as _, Context, Entity, Global, Task};
use owncord_bridge::spawn_tokio;
use owncord_client::players::{PlayedSong, PlayerStore, SEES_SONGS, Song, SongLook};
use owncord_client::settings::registry;
use owncord_client::types::ServerPolicies;
use owncord_client::{ClientHandle, SettingsStore};
use owncord_viewmodel::ViewModels;

use crate::sharing::{Now, Sharing, follow_changes};

/// Between two looks: the server takes a new song once in this time.
pub const LISTEN_EVERY: Duration = Duration::from_secs(10);
/// Before the second look when the first got no answer: a read that an earlier
/// look began may have been in its way.
const LISTEN_AGAIN: Duration = Duration::from_secs(2);

/// The song a look heard, `Some(None)` for silence; `None` when the system did
/// not say.
pub type Heard = Option<Option<Song>>;

/// The computer and the servers: the real ones, or a fake in tests.
pub trait Jukebox: 'static {
    /// The song that plays, without the hidden players.
    fn listen(&self, players: &Arc<PlayerStore>, cx: &App) -> Task<Heard>;
    /// Tells every server.
    fn share(&self, song: Option<&PlayedSong>);
}

struct Computer(ClientHandle, SongLook);

impl Jukebox for Computer {
    fn listen(&self, players: &Arc<PlayerStore>, cx: &App) -> Task<Heard> {
        let (look, players) = (self.1.clone(), Arc::clone(players));
        let heard = spawn_tokio(cx, async move { look.look(&players).await });
        cx.background_executor()
            .spawn(async move { heard.await.ok()? })
    }

    fn share(&self, song: Option<&PlayedSong>) {
        self.0.share_song(song);
    }
}

/// The song others see.
#[derive(Clone, PartialEq, Eq)]
pub struct SongNow {
    /// Its title.
    pub title: String,
    /// The player's name.
    pub player: String,
    player_id: String,
}

/// The song shared from this computer.
pub struct MusicDesk {
    store: Arc<PlayerStore>,
    jukebox: Rc<dyn Jukebox>,
    sharing: Sharing<Task<()>, SongNow>,
    _changes: [Task<()>; 2],
}

struct GlobalDesk(Entity<MusicDesk>);

impl Global for GlobalDesk {}

/// Starts it. Does nothing where songs cannot be read.
pub fn init_music(
    store: Arc<PlayerStore>,
    handle: &ClientHandle,
    models: &Entity<ViewModels>,
    cx: &mut App,
) {
    if SEES_SONGS {
        let computer = Rc::new(Computer(handle.clone(), SongLook::default()));
        init_music_with(store, handle.settings(), models, computer, cx);
    }
}

/// [`init_music`] over `jukebox` (tests).
pub fn init_music_with(
    store: Arc<PlayerStore>,
    settings: Arc<SettingsStore>,
    models: &Entity<ViewModels>,
    jukebox: Rc<dyn Jukebox>,
    cx: &mut App,
) {
    let desk = cx.new(|cx: &mut Context<MusicDesk>| {
        let changes = follow_changes(
            store.subscribe(),
            &settings,
            models,
            MusicDesk::chosen,
            MusicDesk::follow,
            cx,
        );
        let mut desk = MusicDesk {
            store,
            jukebox,
            sharing: Sharing::new(
                settings,
                models.clone(),
                registry::SHARE_MUSIC,
                ServerPolicies::shows_songs,
            ),
            _changes: changes,
        };
        desk.follow(cx);
        desk
    });
    cx.set_global(GlobalDesk(desk));
}

impl MusicDesk {
    /// The app's; `None` where songs cannot be read.
    #[must_use]
    pub fn get(cx: &App) -> Option<Entity<Self>> {
        cx.try_global::<GlobalDesk>().map(|d| d.0.clone())
    }

    /// The user's choices.
    #[must_use]
    pub fn store(&self) -> &Arc<PlayerStore> {
        &self.store
    }

    /// What the settings page says; `None` while the first look is under way.
    #[must_use]
    pub fn now(&self, cx: &App) -> Option<Now<SongNow>> {
        self.sharing.now(cx, SongNow::clone)
    }

    /// The user changed a choice: a look under way does not know it.
    fn chosen(&mut self, cx: &mut Context<Self>) {
        if (self.sharing).look_anew(|song| self.store.is_hidden(&song.player_id)) {
            self.jukebox.share(None);
        }
        self.follow(cx);
    }

    /// Starts or stops looking.
    fn follow(&mut self, cx: &mut Context<Self>) {
        let Some(on) = self.sharing.turn(cx) else {
            return;
        };
        cx.notify();
        if on {
            self.sharing.look(Self::keep_listening(cx));
        } else {
            self.jukebox.share(None);
        }
    }

    fn keep_listening(cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            let mut wait = LISTEN_AGAIN;
            loop {
                let listen =
                    |this: &mut Self, cx: &mut Context<Self>| this.jukebox.listen(&this.store, cx);
                let Ok(heard) = this.update(cx, listen) else {
                    return;
                };
                let heard = heard.await;
                let next = if heard.is_some() { LISTEN_EVERY } else { wait };
                if this.update(cx, |this, cx| this.hear(heard, cx)).is_err() {
                    return;
                }
                cx.background_executor().timer(next).await;
                wait = LISTEN_EVERY;
            }
        })
    }

    fn hear(&mut self, heard: Heard, cx: &mut Context<Self>) {
        // Not known is not silence: what is shown stays.
        let unknown = heard.is_none() && self.sharing.found().is_some();
        if unknown || !self.sharing.is_on(cx) {
            return;
        }
        let song = heard.flatten();
        let shared = song.as_ref().and_then(|song| self.store.to_share(song));
        self.jukebox.share(shared.as_ref());
        let now = song.filter(|_| shared.is_some()).map(|song| SongNow {
            title: song.title,
            player: song.player,
            player_id: song.player_id,
        });
        if self.sharing.find(now) {
            cx.notify();
        }
    }
}
