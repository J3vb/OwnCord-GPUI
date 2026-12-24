//! What checks for newer versions of the app and installs them, for
//! `owncord_services::updates` (D-362, D-363).

use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;

use feat_settings::{FirstStart, UpdateButton};
use gpui::{AnyView, App, Entity, Subscription, Task};
use owncord_bridge::spawn_tokio;
use owncord_client::settings::{SettingGroup, SettingsStore, registry};
use owncord_client::updater::{Offer, ServerEpoch, UpdateError, Updater, Verdict};
use owncord_client::{AppPaths, ProfileStore, SavedServer};
use owncord_services::updates::{Ready, UpdateHost, init_updates};
use owncord_viewmodel::{ServerList, ViewModels};

struct Host {
    updater: Arc<Updater>,
    profiles: Arc<ProfileStore>,
    servers: Entity<ServerList>,
}

/// What is known of `server`, whose last sign-in `open` still runs.
fn epoch_of(server: &SavedServer, open: bool) -> ServerEpoch {
    ServerEpoch {
        key: server.key.clone(),
        name: server.shown_name().to_owned(),
        epoch: server.epoch.map(|(epoch, _)| epoch),
        last_used: server.last_connected.filter(|_| !open),
    }
}

impl UpdateHost for Host {
    fn check(&self, asked: bool, cx: &mut App) -> Task<Result<Verdict, UpdateError>> {
        let updater = Arc::clone(&self.updater);
        let shown = self.servers.read(cx).entries();
        let open = |s: &SavedServer| shown.iter().any(|e| *e.key == *s.key && e.reached);
        let servers: Vec<_> = (self.profiles.list().iter())
            .map(|s| epoch_of(s, open(s)))
            .collect();
        let check = spawn_tokio(cx, async move { updater.check(&servers, asked).await });
        // Without an answer the app is closing.
        cx.background_executor()
            .spawn(async move { check.await.unwrap_or(Err(UpdateError::Network)) })
    }

    fn download(
        &self,
        offer: Offer,
        progress: Arc<AtomicU64>,
        cx: &mut App,
    ) -> Task<Result<Box<dyn Ready>, UpdateError>> {
        let updater = Arc::clone(&self.updater);
        let download = spawn_tokio(cx, async move { updater.download(&offer, progress).await });
        cx.background_executor().spawn(async move {
            let ready = download.await.unwrap_or(Err(UpdateError::Network))?;
            Ok(Box::new(ready) as Box<dyn Ready>)
        })
    }

    fn may_quit(&self, cx: &mut App) -> bool {
        !crate::platform::held_for_secret(cx)
    }

    fn restart(&self, cx: &mut App) {
        // The Windows installer waits for the end of this process and starts
        // the new version itself.
        if !cfg!(windows) {
            crate::restart::after_quit();
        }
        crate::platform::quit(cx);
    }
}

/// What runs once the app updates itself. Keep `task` and `signed_in` for as
/// long as the app runs.
pub struct Updating {
    /// Follows the switch in the settings.
    pub task: Task<()>,
    /// Follows the saved servers.
    pub signed_in: Subscription,
    /// Says on the first start what the app will do; goes over every screen.
    pub notice: AnyView,
}

/// Lets the app update itself, when this build can: `paths` is where it
/// remembers what it saw. The button goes into the top bar.
pub fn start(
    paths: Option<&AppPaths>,
    profiles: Arc<ProfileStore>,
    store: Arc<SettingsStore>,
    models: &Entity<ViewModels>,
    cx: &mut App,
) -> Option<Updating> {
    let updater = Updater::of_this_app(env!("CARGO_PKG_VERSION"), paths?)?;
    let host = Host {
        updater: Arc::new(updater),
        profiles: Arc::clone(&profiles),
        servers: models.read(cx).servers.clone(),
    };
    Some(start_with(Rc::new(host), profiles, store, models, cx))
}

/// [`start`] with a given host.
pub fn start_with(
    host: Rc<dyn UpdateHost>,
    profiles: Arc<ProfileStore>,
    store: Arc<SettingsStore>,
    models: &Entity<ViewModels>,
    cx: &mut App,
) -> Updating {
    let updates = init_updates(host, cx);
    let button = UpdateButton::new(updates.clone(), cx);
    owncord_ui::chrome::set_in_top_bar(button.into(), cx);
    let notice = {
        let (store, profiles) = (Arc::clone(&store), Arc::clone(&profiles));
        FirstStart::new(
            store,
            models.clone(),
            move || profiles.list().is_empty(),
            cx,
        )
    };
    // Nothing is asked before the sign-in screen has said so: with the first
    // saved server the user has been there (UI-134).
    let mut switch = store.subscribe(SettingGroup::App);
    let follow = move |cx: &mut App| {
        let on = store.bool(registry::UPDATE_CHECKS) && !profiles.list().is_empty();
        updates.update(cx, |u, cx| u.set_background(on, cx));
    };
    follow(cx);
    let servers = models.read(cx).servers.clone();
    let again = follow.clone();
    let signed_in = cx.observe(&servers, move |_, cx| again(cx));
    let task = cx.spawn(async move |cx| {
        while switch.changed().await.is_ok() {
            cx.update(&follow);
        }
    });
    Updating {
        task,
        signed_in,
        notice: notice.into(),
    }
}
