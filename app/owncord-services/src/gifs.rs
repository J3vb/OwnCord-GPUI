//! GIFs to pick (D-351): the search of the user's own server, one page after
//! another, and the saved GIFs of each sign-in, which the picker and the
//! stars on messages share. Rules as the current client's
//! (J3vb/OwnCord `Client/src/lib/media/gifPager.ts` and
//! `Client/src/stores/gifFavorites.store.ts`).

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::sync::Arc;

use gpui::{App, AppContext as _, Context, Entity, Global, Task};
use owncord_bridge::{Tokio, spawn_tokio};
use owncord_client::ClientHandle;
use owncord_client::gifs::{Gif, GifError, GifPage, GifsApi};
use owncord_client::types::SessionId;
use owncord_ui::{Key, Text, Toast, ToastKind};
use owncord_viewmodel::{ConnectionBadge, ViewModels};

/// What a server's choice about other sites calls the picker: it is one
/// item, and before the user lets it load not even the query leaves.
pub const PICKER_ITEM: &str = "gif-picker";

/// Where the calls of a sign-in come from: the client, or a fake in tests.
pub trait GifSource: 'static {
    /// The calls of `session`; `None` once it ended.
    fn gifs(&self, session: SessionId) -> Option<Arc<dyn GifsApi>>;
}

impl GifSource for ClientHandle {
    fn gifs(&self, session: SessionId) -> Option<Arc<dyn GifsApi>> {
        Some(Arc::new(self.gifs(session)?))
    }
}

/// What is known of one sign-in's GIFs.
#[derive(Default)]
struct Server {
    /// Newest first.
    saved: Vec<Gif>,
    /// The list was read, or is being read.
    asked: bool,
    /// The list was asked for at least once, whatever came of it.
    tried: bool,
    /// The server is too old to save GIFs.
    unsupported: bool,
    /// The server offers no GIFs.
    disabled: bool,
    /// GIFs whose star is on its way to the server.
    pending: HashSet<Arc<str>>,
}

/// The saved GIFs of every sign-in. Views observe it to redraw their stars.
#[derive(Default)]
pub struct SavedGifs {
    servers: HashMap<SessionId, Server>,
}

/// The app's GIFs.
#[derive(Clone)]
pub struct GifDesk {
    source: std::rc::Rc<dyn GifSource>,
    /// The saved GIFs.
    pub saved: Entity<SavedGifs>,
}

impl Global for GifDesk {}

/// Starts the GIFs; before this there is no GIF picker.
pub fn init_gifs(source: std::rc::Rc<dyn GifSource>, cx: &mut App) {
    let saved = cx.new(|_| SavedGifs::default());
    cx.set_global(GifDesk { source, saved });
}

/// Runs `call` on the client's runtime, or here when there is none (tests).
fn run<T: Send + 'static>(
    call: impl Future<Output = Result<T, GifError>> + Send + 'static,
    cx: &App,
) -> Task<Result<T, GifError>> {
    if cx.has_global::<Tokio>() {
        let task = spawn_tokio(cx, call);
        cx.spawn(async move |_| task.await.unwrap_or(Err(GifError::Failed)))
    } else {
        cx.background_executor().spawn(call)
    }
}

impl GifDesk {
    /// The desk, once the app started it.
    pub fn get(cx: &App) -> Option<Self> {
        cx.try_global::<Self>().cloned()
    }

    /// Whether GIFs can be picked on `session`'s server, as far as is known.
    pub fn offered(session: SessionId, cx: &App) -> bool {
        Self::get(cx).is_some_and(|d| {
            let known = d.saved.read(cx).servers.get(&session);
            !known.is_some_and(|s| s.disabled)
        })
    }

    /// Reads a page of `query` from `pos`; what is popular now when `query`
    /// is empty. A server that offers no GIFs is remembered as such.
    pub fn page(
        session: SessionId,
        query: String,
        pos: Option<String>,
        cx: &mut App,
    ) -> Task<Result<GifPage, GifError>> {
        let Some((desk, api)) =
            Self::get(cx).and_then(|d| d.source.gifs(session).map(|api| (d, api)))
        else {
            return Task::ready(Err(GifError::Failed));
        };
        let answer = run(async move { api.page(query, pos).await }, cx);
        cx.spawn(async move |cx| {
            let page = answer.await;
            if page == Err(GifError::Disabled) {
                desk.saved.update(cx, |s, cx| {
                    s.servers.entry(session).or_default().disabled = true;
                    cx.notify();
                });
            }
            page
        })
    }

    /// Reads `session`'s saved GIFs unless they are here or on their way.
    pub fn read_saved(session: SessionId, cx: &mut App) {
        let Some(desk) = Self::get(cx) else {
            return;
        };
        let first = desk.saved.update(cx, |s, _| {
            let server = s.servers.entry(session).or_default();
            server.tried = true;
            !std::mem::replace(&mut server.asked, true)
        });
        let Some(api) = desk.source.gifs(session).filter(|_| first) else {
            return;
        };
        let answer = run(async move { api.favorites().await }, cx);
        let saved = desk.saved.downgrade();
        cx.spawn(async move |cx| {
            let answer = answer.await;
            saved.update(cx, |s, cx| s.read(session, answer, cx)).ok();
        })
        .detach();
    }

    /// As [`Self::read_saved`], for a star on a message: a list that could
    /// not be read is not asked for again, since a row is drawn many times.
    pub fn read_saved_once(session: SessionId, cx: &mut App) {
        let tried = Self::get(cx)
            .and_then(|d| d.saved.read(cx).servers.get(&session).map(|s| s.tried))
            .unwrap_or_default();
        if !tried {
            Self::read_saved(session, cx);
        }
    }

    /// Whether the GIF at `url` is saved; `None` when `session`'s server
    /// saves no GIFs, or there are none to pick at all.
    pub fn star(session: SessionId, url: &str, cx: &App) -> Option<bool> {
        let desk = Self::get(cx)?;
        let saved = desk.saved.read(cx);
        saved.supported(session).then(|| saved.has(session, url))
    }

    /// Saves `gif`, or takes it out again. It shows at once and goes back
    /// when the server refuses.
    pub fn toggle(session: SessionId, gif: Gif, cx: &mut App) {
        let Some(desk) = Self::get(cx) else {
            return;
        };
        let Some(api) = desk.source.gifs(session) else {
            Toast::new(ToastKind::Error, Text::new(Key::GifSaveFailed)).show(cx);
            return;
        };
        let Some(undo) = desk.saved.update(cx, |s, cx| s.flip(session, &gif, cx)) else {
            return;
        };
        let url = Arc::clone(&gif.url);
        let on = undo.is_none();
        let call = async move {
            if on {
                api.save(gif).await
            } else {
                api.unsave(gif.url).await
            }
        };
        let answer = run(call, cx);
        let saved = desk.saved.downgrade();
        cx.spawn(async move |cx| {
            let answer = answer.await;
            let live = saved.update(cx, |s, cx| {
                let Some(server) = s.servers.get_mut(&session) else {
                    return false;
                };
                server.pending.remove(&url);
                if answer.is_err() {
                    match undo {
                        None => server.saved.retain(|g| g.url != url),
                        Some((at, gif)) => {
                            server.saved.insert(at.min(server.saved.len()), gif);
                        }
                    }
                    cx.notify();
                }
                true
            });
            if let (Err(e), Ok(true)) = (answer, live) {
                let why = match e {
                    GifError::Full => Key::GifSavedFull,
                    _ => Key::GifSaveFailed,
                };
                cx.update(|cx| Toast::new(ToastKind::Error, Text::new(why)).show(cx));
            }
        })
        .detach();
    }
}

/// Forgets the GIFs of the sign-ins that ended, asks a server that is back
/// again what it offers, and redraws the messages when a star on them may
/// have changed.
pub fn follow_sessions(models: &Entity<ViewModels>, cx: &mut App) {
    if let Some(desk) = GifDesk::get(cx) {
        let models = models.downgrade();
        cx.observe(&desk.saved, move |_, cx| {
            models.update(cx, |m, cx| m.redraw_windows(cx)).ok();
        })
        .detach();
    }
    let servers = models.read(cx).servers.clone();
    let mut connected: HashSet<SessionId> = HashSet::new();
    cx.observe(&servers, move |servers, cx| {
        let Some(desk) = GifDesk::get(cx) else {
            return;
        };
        let entries = servers.read(cx).entries();
        let live: HashSet<SessionId> = entries.iter().filter_map(|e| e.session).collect();
        let now: HashSet<SessionId> = (entries.iter())
            .filter(|e| e.badge == ConnectionBadge::Connected)
            .filter_map(|e| e.session)
            .collect();
        let back: Vec<SessionId> = now.difference(&connected).copied().collect();
        connected = now;
        desk.saved.update(cx, |s, cx| {
            s.servers.retain(|id, _| live.contains(id));
            for session in back {
                s.reconnected(session, cx);
            }
        });
    })
    .detach();
}

impl SavedGifs {
    /// `session`'s saved GIFs, newest first.
    pub fn list(&self, session: SessionId) -> &[Gif] {
        self.servers
            .get(&session)
            .map_or(&[], |s| s.saved.as_slice())
    }

    /// Whether the GIF at `url` is saved.
    pub fn has(&self, session: SessionId, url: &str) -> bool {
        self.list(session).iter().any(|g| &*g.url == url)
    }

    /// `session` is connected again: its server may have started with other
    /// settings, or as a newer version.
    fn reconnected(&mut self, session: SessionId, cx: &mut Context<Self>) {
        let Some(server) = self.servers.get_mut(&session) else {
            return;
        };
        if server.disabled || server.unsupported {
            server.disabled = false;
            server.unsupported = false;
            server.tried = false;
            cx.notify();
        }
    }

    /// Whether `session`'s server saves GIFs, as far as is known.
    pub fn supported(&self, session: SessionId) -> bool {
        !self.servers.get(&session).is_some_and(|s| s.unsupported)
    }

    fn read(
        &mut self,
        session: SessionId,
        answer: Result<Vec<Gif>, GifError>,
        cx: &mut Context<Self>,
    ) {
        // The session ended meanwhile.
        let Some(server) = self.servers.get_mut(&session) else {
            return;
        };
        match answer {
            Ok(list) => {
                server.unsupported = false;
                // What the user saved or took out meanwhile stands.
                for gif in list {
                    let known = server.saved.iter().any(|g| g.url == gif.url);
                    if !known && !server.pending.contains(&gif.url) {
                        server.saved.push(gif);
                    }
                }
            }
            Err(e) => {
                server.unsupported |= e == GifError::Unsupported;
                // The next picker asks again.
                server.asked = false;
            }
        }
        cx.notify();
    }

    /// Puts `gif` in the list or takes it out. Returns where it stood when
    /// it was in, and nothing at all while its last change is on its way.
    #[expect(
        clippy::option_option,
        reason = "not changed, added, or taken out from a place"
    )]
    fn flip(
        &mut self,
        session: SessionId,
        gif: &Gif,
        cx: &mut Context<Self>,
    ) -> Option<Option<(usize, Gif)>> {
        let server = self.servers.entry(session).or_default();
        if !server.pending.insert(Arc::clone(&gif.url)) {
            return None;
        }
        cx.notify();
        Some(match server.saved.iter().position(|g| g.url == gif.url) {
            Some(at) => Some((at, server.saved.remove(at))),
            None => {
                server.saved.insert(0, gif.clone());
                None
            }
        })
    }
}
