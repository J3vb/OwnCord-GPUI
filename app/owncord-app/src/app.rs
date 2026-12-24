//! Start-up and wiring (section 3.1, 3.6): the runtime, the client, the
//! view models and their pump, the features' destinations, the main window
//! and shutdown.

use std::collections::HashSet;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use feat_settings::{
    KeptSecret, SettingsActions, Shortcuts, SignInNotice, WhatsNew, bad_ending::BadEnding,
};
use gpui::{App, AppContext as _, Entity, Size, Task, WindowOptions, px, size};
use owncord_bridge::{Quit, QuitSteps, RuntimeSlot, ShutdownPlan, Tokio, Wake, spawn_tokio};
use owncord_client::event_log::{CallPhase, Event, EventLog, Link};
use owncord_client::last_run::{LeftRun, RunWatch};
use owncord_client::platform::{self as os, InstanceLock, InstanceRequest, PlatformEvent};
use owncord_client::settings::registry as setting;
use owncord_client::types::{CallStatus, ConnectionState, SessionId};
use owncord_client::{ClientHandle, PersistRoot, Persistence, SettingGroup, SettingsStore};
use owncord_ui::DestinationRegistry;
use owncord_ui::text::{Key, Text};
use owncord_viewmodel::{Layout, MainContent, NotifyLevels, ViewModels, start_pump};

use crate::alerts;
use crate::chat::ClientChat;
use crate::connect_backend::ClientConnect;
use crate::logging::Logs;
use crate::platform::{InstanceListener, MainWindow, ReopenMain};
use crate::settings::ClientSettings;
use crate::shell::AppShell;
use feat_chat::CallCard;

/// Called once the main window is open.
pub type OnStarted = Box<dyn FnOnce(Started, &mut App)>;

/// What `run` needs besides defaults.
pub struct RunConfig {
    /// The main window's size.
    pub window_size: Size<gpui::Pixels>,
    /// Called once the window is open (measurements, screenshots).
    pub on_started: Option<OnStarted>,
    /// The single-instance lock this process holds and its own launch
    /// request (design note `docs/architecture-notes/platform.md` section
    /// 2); `None` runs without single-instance handling (tests,
    /// measurements).
    pub instance: Option<(Arc<InstanceLock>, InstanceRequest)>,
    /// The system started the app at login, not the user.
    pub at_login: bool,
    /// Where pins and saved servers are kept; `None` keeps them in memory
    /// for this run (tests, measurements).
    pub persist: Option<PersistRoot>,
    /// The installed log; by default none is written (tests, measurements).
    pub logs: Logs,
    /// The watch over this run, and the last run when it did not come to
    /// its end (D-353); none in tests and measurements.
    pub run: Option<(RunWatch, Option<LeftRun>)>,
}

impl Default for RunConfig {
    fn default() -> Self {
        Self {
            window_size: size(px(1280.), px(800.)),
            on_started: None,
            instance: None,
            at_login: false,
            persist: None,
            logs: Logs::default(),
            run: None,
        }
    }
}

/// The running app's parts, for `RunConfig::on_started`.
pub struct Started {
    /// The client.
    pub client: ClientHandle,
    /// The view models.
    pub models: Entity<ViewModels>,
}

/// Why the app could not start.
#[derive(Debug, thiserror::Error)]
pub enum StartError {
    /// The async runtime did not start.
    #[error("the async runtime did not start: {0}")]
    Runtime(#[from] std::io::Error),
    /// The client did not start.
    #[error("the client did not start: {0}")]
    Client(#[from] owncord_client::ClientError),
}

/// Tasks and subscriptions that live as long as the app.
struct AppTasks {
    _tasks: Vec<Task<()>>,
    _subscriptions: Vec<gpui::Subscription>,
}

impl gpui::Global for AppTasks {}

/// Keeps the pump and the app-wide subscriptions alive until the app ends
/// (G-125: a detached task that never wakes would be dropped with them).
fn keep_for_app_lifetime(
    tasks: Vec<Task<()>>,
    subscriptions: Vec<gpui::Subscription>,
    cx: &mut App,
) {
    cx.set_global(AppTasks {
        _tasks: tasks,
        _subscriptions: subscriptions,
    });
}

/// The smallest window the shell lays out: below 900 px wide it folds the
/// sidebar away (`docs/design.md` UI-10).
pub const MIN_WINDOW: Size<gpui::Pixels> = Size {
    width: px(640.),
    height: px(480.),
};

/// Runs the app until the last window closes.
///
/// # Errors
///
/// When the runtime or the client cannot start.
pub fn run(mut config: RunConfig) -> Result<(), StartError> {
    owncord_client::platform::give_large_blocks_back();
    let instance = config.instance.take();
    let slot = RuntimeSlot::build()?;
    let wake = Arc::new(Wake::new());
    let client = {
        let rt = slot
            .handle()
            .ok_or(owncord_client::ClientError::NoRuntime)?;
        let _enter = rt.enter();
        let persistence = match &config.persist {
            Some(root) => Persistence::open(root),
            None => Persistence::in_memory(),
        };
        // The LiveKit engine and its signalling clients, before any join;
        // nothing media-related starts until the first call (D-59).
        let w = Arc::clone(&wake);
        let client = crate::voice::start_client(Arc::clone(&persistence.pins), move || w.wake())?;
        client
            .handle()
            .set_peer_pins(Arc::clone(&persistence.peer_pins));
        client
            .handle()
            .set_peer_volumes(Arc::clone(&persistence.peer_volumes));
        persistence.attach_settings(&client.handle().settings());
        (client, persistence)
    };
    let (client, persistence) = client;
    let handle = client.handle();
    let logs = std::mem::take(&mut config.logs);
    let (run, left) = config.run.take().unzip();
    let history = Arc::new(EventLog::new(logs.dir.as_deref()));
    handle.set_event_log(Arc::clone(&history));
    let (events_tx, events) = os::platform_events();
    let first_event = instance.as_ref().map(|(_, req)| os::event_for(&req.launch));
    let serving = instance.map(|(lock, _)| lock).zip(slot.handle());
    let card = crate::graphics::pick(&handle.settings(), &persistence);
    // The tray belongs to a real run, not to tests or measurements.
    let with_tray = serving.is_some();
    let hidden = with_tray && crate::platform::starts_hidden(config.at_login, &handle.settings());
    if hidden {
        card.wait_for_window();
    }
    owncord_ui::kit::application().run(move |cx| {
        owncord_ui::init(cx);
        cx.set_global(card);
        owncord_services::init_themes(Arc::clone(&persistence.themes), cx);
        crate::theme_keep::init(cx);
        crate::appearance::follow(handle.settings(), cx);
        crate::notifications::follow(handle.settings(), cx);
        crate::platform::follow_settings(handle.settings(), cx);
        crate::logging::follow(logs.clone(), &handle.settings(), cx);
        follow_event_switch(&handle.settings(), Arc::clone(&history), cx);
        history.record(Event::Started {
            version: env!("CARGO_PKG_VERSION"),
            os: std::env::consts::OS,
        });
        let health =
            crate::health::start(Arc::clone(&history), logs.errors.clone(), run.clone(), cx);
        Tokio::init(cx, slot);
        owncord_services::init_pictures(handle.media_fetch(), cx);
        owncord_services::init_downloads(handle.file_saver(), cx);
        owncord_services::init_uploads(std::sync::Arc::new(handle.uploads()), cx);
        let uploads = handle.uploads();
        owncord_services::init_picture_upload(
            std::rc::Rc::new(move |session, place, picture| {
                uploads.set_picture(session, place, picture)
            }),
            cx,
        );
        owncord_services::init_gifs(std::rc::Rc::new(handle.clone()), cx);
        let consent = handle.consent();
        consent.set_profiles(Arc::clone(&persistence.profiles));
        owncord_services::init_external_content(consent, cx);
        owncord_services::init_trusted_sites(Arc::clone(&persistence.trusted_sites), cx);
        crate::certificates::init(&persistence, handle.clone(), cx);
        owncord_services::init_clips(
            handle.clip_fetch(),
            std::sync::Arc::new(crate::voice::ClipDevice),
            cx,
        );
        let microphone = crate::voice::MessageMicrophone(handle.settings());
        owncord_services::init_recording(std::sync::Arc::new(microphone), cx);
        #[cfg(windows)]
        if let Some((paths, _)) = persistence.disk() {
            crate::youtube::start(paths.cache_dir().join("player"), cx);
        }
        let models = build_models(&handle, cx);
        owncord_services::follow_reconnects(&models, cx);
        owncord_services::forget_left_pictures(&models, cx);
        owncord_services::gifs::follow_sessions(&models, cx);
        let times = models.read(cx).times.clone();
        crate::time_format::follow(&times, handle.settings(), os::region(), cx);
        crate::text_images::follow(handle.settings(), models.downgrade(), cx);
        crate::streamer::start(handle.settings(), &models, cx);
        let about = (handle.clone(), logs.dir.clone());
        owncord_services::init_support(
            Rc::new(move |tests| crate::settings::report_parts(&about.0, about.1.clone(), tests)),
            left.flatten(),
            cx,
        );
        owncord_services::init_games(Arc::clone(&persistence.games), &handle, &models, cx);
        alerts::install_silent(cx);
        let (queue, weak) = (handle.alerts(), models.downgrade());
        // A queued alert wakes the pump too; draining once no deltas are
        // left over finds the view models holding what it is about.
        let drain = move |cx: &mut App| {
            if let Some(models) = weak.upgrade() {
                alerts::drain(&queue, &models, cx);
            }
        };
        let pump = start_pump(&models, handle.deltas(), wake, drain, cx);
        let mut watchers = publish_navigation(&models, &handle, cx);
        let levels = models.read(cx).notify_levels.clone();
        let (choices, settings) = (Arc::clone(&persistence.notify_choices), handle.settings());
        levels.update(cx, |l, cx| {
            *l = NotifyLevels::new(choices, settings);
            cx.notify();
        });
        let (file, sink) = persistence.layout.clone();
        let layout = models.read(cx).layout.clone();
        layout.update(cx, |l, cx| {
            *l = Layout::new(file, sink);
            cx.notify();
        });
        watchers.push(crate::notifications::end_mutes(&levels, cx));
        watchers.push(ViewModels::follow_levels(&models, cx));
        watchers.push(ViewModels::follow_layout(&models, cx));
        crate::server_choices::follow(&models, cx);
        watch_call(&handle, &models, cx);
        crate::voice_notices::follow(&handle, &models, cx);
        // Before any call: the first join starts with them.
        let voice_client = handle.clone();
        watchers.push(crate::self_voice::keep(
            handle.settings(),
            &models,
            move |control| match control {
                owncord_viewmodel::VoiceControl::Mute(on) => voice_client.set_voice_muted(on),
                owncord_viewmodel::VoiceControl::Deafen(on) => voice_client.set_voice_deafened(on),
            },
            cx,
        ));
        watchers.push(crate::sounds::install(
            Arc::new(crate::voice::SoundDevice::default()),
            handle.settings(),
            {
                let handle = handle.clone();
                Rc::new(move |session| handle.has_session(session))
            },
            &models,
            cx,
        ));
        watchers.push(crate::call_alerts::install(&handle.settings(), &models, cx));
        watchers.extend(crate::saved_files::follow(
            persistence.problems(),
            &models,
            cx,
        ));
        let mut unsaved = vec![handle.unsent_unwritten()];
        unsaved.extend(persistence.disk().map(|(_, writer)| writer.unsaved()));
        let save_notice = crate::save_notice::follow(unsaved, cx);
        let connect = ClientConnect::new(handle.clone(), &persistence).arranging(&layout);
        let settings: Rc<dyn SettingsActions> = Rc::new(ClientSettings(
            handle.clone(),
            connect.clone(),
            models.downgrade(),
            logs.clone(),
        ));
        let chat = Rc::new(ClientChat(
            handle.clone(),
            connect.clone(),
            models.downgrade(),
        ));
        let profiles = feat_profiles::start(models.clone(), Rc::clone(&chat) as _, cx);
        let call_card = cx.new(|cx| CallCard::new(models.clone(), chat, cx));
        watchers.push(crate::call_keys::start(
            call_card.clone(),
            models.clone(),
            cx,
        ));
        crate::moderation::start_notices(&handle, &models, cx);
        let updating = crate::updates::start(
            persistence.disk().map(|(paths, _)| paths),
            Arc::clone(&persistence.profiles),
            handle.settings(),
            &models,
            cx,
        );
        let mut notices = vec![
            call_card.into(),
            profiles.into(),
            SignInNotice::start(models.clone(), Rc::clone(&settings), cx).into(),
            Shortcuts::start(&models, Rc::clone(&settings), cx).into(),
            WhatsNew::start(
                env!("CARGO_PKG_VERSION"),
                feat_settings::release_notes::bundled(),
                handle.settings(),
                models.clone(),
                cx,
            )
            .into(),
            KeptSecret::install(cx).into(),
            BadEnding::start(models.clone(), cx).into(),
            crate::theme_keep::KeepTheme::new(cx).into(),
        ];
        let quitting = connect.clone();
        if hidden {
            tracing::info!("started at login: the window waits in the tray");
        }
        let registry = Rc::new(destinations(&models, &handle, connect, settings, cx));
        install_quit(
            handle.clone(),
            Box::pin(async move { quitting.end_run_sessions().await }),
            Box::pin(persistence.stop()),
            Box::new(exit_after_hang),
            cx,
        );
        Quit::on_start(cx, move || {
            if let Some(run) = &run {
                run.ended();
            }
            history.record(Event::Quit);
            history.flush(crate::logging::FLUSH);
        });
        let (key_changes, key_calls) = crate::voice_keys::start(handle.clone(), &models, cx);
        watchers.push(key_calls);
        let mut tasks = vec![pump, key_changes, health];
        tasks.extend(save_notice);
        if let Some(updating) = updating {
            tasks.push(updating.task);
            watchers.push(updating.signed_in);
            notices.push(updating.notice);
        }
        let notices: Rc<[gpui::AnyView]> = notices.into();
        if let Some((lock, rt)) = serving {
            let _enter = rt.enter();
            serve_later_launches(&lock, events_tx.clone(), cx);
            // Other apps' key presses belong to a real run only.
            tasks.push(crate::voice_keys::start_global(cx));
        }
        let (dispatch, pending) = crate::platform::dispatch(events, models.clone(), cx);
        watchers.push(pending);
        if with_tray {
            crate::tray::install(handle.clone(), models.downgrade(), logs.dir.clone(), cx);
            // Before the tray starts: its icon shows the count this keeps.
            watchers.push(crate::platform::watch_unread(
                &models,
                crate::tray::text(),
                cx,
            ));
        }
        let ([idle_poll, idle_voice], idle_keys) = crate::idle::start(handle.clone(), cx);
        watchers.push(idle_keys);
        let network = spawn_tokio(cx, handle.clone().follow_network());
        let network = cx.spawn(async move |_| {
            network.await.ok();
        });
        tasks.extend([dispatch, idle_poll, idle_voice, network]);
        keep_for_app_lifetime(tasks, watchers, cx);
        if let Some(first) = first_event.filter(|e| *e != PlatformEvent::Activate) {
            events_tx.offer(first);
        }
        keep_reopening(config.window_size, &models, &registry, &notices, cx);
        crate::thread_links::set_jumps(&handle, cx);
        cx.set_global(MainWindow::default());
        if hidden {
            crate::platform::start_hidden(cx);
        } else {
            open_main_window(config, models, registry, notices, handle, logs.dir, cx);
        }
        if with_tray {
            start_tray(events_tx.clone(), cx);
            start_notifier(events_tx.clone(), cx);
        }
    });
    // Keep the client (and its output router) alive for the whole run.
    drop(client);
    Ok(())
}

/// Follows `logs.events` in `store`: off stops the event log and deletes it.
fn follow_event_switch(store: &SettingsStore, events: Arc<EventLog>, cx: &mut App) {
    let mut rx = store.subscribe(SettingGroup::Logs);
    events.set_on(rx.borrow_and_update().bool(setting::EVENT_LOG));
    cx.spawn(async move |_| {
        while rx.changed().await.is_ok() {
            let on = rx.borrow_and_update().bool(setting::EVENT_LOG);
            events.set_on(on);
        }
    })
    .detach();
}

fn build_models(client: &ClientHandle, cx: &mut App) -> Entity<ViewModels> {
    let ack = client.clone();
    let tz = crate::time_format::system_zone();
    let pictures = owncord_services::Pictures::session_ender(cx);
    let clips = owncord_services::Clips::session_ender(cx);
    let recordings = owncord_services::recording_ender(cx);
    let models = cx.new(|cx| {
        ViewModels::new(
            cx,
            tz,
            Rc::new(move |s| {
                pictures(s);
                clips(s);
                recordings(s);
                ack.ack_session_ended(s);
            }),
        )
    });
    let empty_group = Text::new(Key::GroupEmptyName).resolve().to_string();
    (models.read(cx).direct.clone()).update(cx, |d, _| d.call_empty_groups(Arc::from(empty_group)));
    models
}

fn destinations(
    models: &Entity<ViewModels>,
    client: &ClientHandle,
    connect: ClientConnect,
    settings: Rc<dyn SettingsActions>,
    cx: &mut App,
) -> DestinationRegistry {
    let mut registry = DestinationRegistry::new();
    let servers = models.read(cx).servers.clone();
    let connect = connect.naming(&servers);
    connect.retry_removals(cx);
    connect.show_kept_icons(cx);
    ask_faces(&connect, &servers, cx);
    feat_connect::register(&mut registry, models.clone(), Rc::new(connect.clone()), cx);
    let chat = ClientChat(client.clone(), connect.clone(), models.downgrade());
    let content = crate::forums::content(models, client, chat.clone(), cx)
        .with(
            MainContent::Moderation,
            crate::moderation::center(client, models),
        )
        .under_members(crate::moderation::banned(client, models));
    feat_chat::register_with_content(
        &mut registry,
        models.clone(),
        Rc::new(chat.clone()),
        Some(crate::call::parts(models, client, chat, cx)),
        content,
        cx,
    );
    feat_settings::register(&mut registry, models.clone(), settings, cx);
    registry
}

/// Asks each server signed in to for its name and icon, once a session.
fn ask_faces(
    connect: &ClientConnect,
    servers: &Entity<owncord_viewmodel::ServerList>,
    cx: &mut App,
) {
    let connect = connect.clone();
    let mut asked: HashSet<SessionId> = HashSet::new();
    cx.observe(servers, move |list, cx| {
        let new: Vec<String> = list
            .read(cx)
            .entries()
            .iter()
            .filter(|e| e.session.is_some_and(|s| asked.insert(s)))
            .map(|e| e.key.to_string())
            .collect();
        for key in new {
            connect.ask_face(&key, cx);
        }
    })
    .detach();
}

/// Publishes `VisiblePanes` on every navigator change (latest wins) and
/// follows the connection state of each signed-in session.
fn publish_navigation(
    models: &Entity<ViewModels>,
    client: &ClientHandle,
    cx: &mut App,
) -> Vec<gpui::Subscription> {
    let m = models.read(cx);
    let (navigator, servers) = (m.navigator.clone(), m.servers.clone());
    let nav_client = client.clone();
    let shown = models.downgrade();
    let publish = cx.observe(&navigator, move |n, cx| {
        // A chat hidden beside a call is not being read.
        shown.update(cx, |m, cx| m.refresh_chat_shown(cx)).ok();
        if let Some(panes) = n.update(cx, |n, _| n.take_publish()) {
            nav_client.navigate(panes);
        }
    });
    let watched: Rc<std::cell::RefCell<HashSet<SessionId>>> = Rc::default();
    let watch_client = client.clone();
    let follow = cx.observe(&servers, move |list, cx| {
        let sessions: Vec<SessionId> = list
            .read(cx)
            .entries()
            .iter()
            .filter_map(|e| e.session)
            .collect();
        for s in sessions {
            if watched.borrow_mut().insert(s) {
                watch_state(&watch_client, s, list.clone(), cx);
                watch_filter(&watch_client, s, list.clone(), cx);
            }
        }
    });
    vec![publish, follow]
}

/// Writes a session's connection changes into the logs.
struct LinkNotes {
    events: Arc<EventLog>,
    session: u64,
    last: Option<Link>,
}

impl LinkNotes {
    fn new(events: Arc<EventLog>, session: SessionId) -> Self {
        Self {
            events,
            session: session.get(),
            last: None,
        }
    }

    fn note(&mut self, state: &ConnectionState) {
        let link = Link::of(state);
        if self.last.replace(link) != Some(link) {
            let session = self.session;
            tracing::info!(session, ?link, "server connection");
            self.events.record(Event::Server { session, link });
        }
    }
}

/// Writes the call's changes into the logs.
struct CallNotes {
    events: Arc<EventLog>,
    last: CallPhase,
}

impl CallNotes {
    fn note(&mut self, status: &CallStatus) {
        let phase = CallPhase::now(status);
        if std::mem::replace(&mut self.last, phase) != phase {
            tracing::info!(?phase, "call");
            self.events.record(Event::Call { phase });
        }
    }
}

fn watch_state(
    client: &ClientHandle,
    session: SessionId,
    servers: Entity<owncord_viewmodel::ServerList>,
    cx: &mut App,
) {
    let Ok(mut rx) = client.connection_state(session) else {
        return;
    };
    let first = rx.borrow().clone();
    let mut noted = LinkNotes::new(client.event_log(), session);
    noted.note(&first);
    servers.update(cx, |s, cx| {
        if s.set_state(session, &first) {
            cx.notify();
        }
    });
    cx.spawn(async move |cx| {
        loop {
            let next = cx.update(|cx| {
                spawn_tokio(cx, async move {
                    let open = rx.changed().await.is_ok();
                    let state: ConnectionState = rx.borrow().clone();
                    (rx, open, state)
                })
            });
            let Ok((back, open, state)) = next.await else {
                return;
            };
            rx = back;
            noted.note(&state);
            servers.update(cx, |s, cx| {
                if s.set_state(session, &state) {
                    cx.notify();
                }
            });
            if !open {
                return;
            }
        }
    })
    .detach();
}

/// Follows whether a filter answers instead of `session`'s server.
fn watch_filter(
    client: &ClientHandle,
    session: SessionId,
    servers: Entity<owncord_viewmodel::ServerList>,
    cx: &mut App,
) {
    let Some(mut rx) = client.filtered(session) else {
        return;
    };
    cx.spawn(async move |cx| {
        loop {
            let on = *rx.borrow_and_update();
            servers.update(cx, |s, cx| {
                if s.set_filtered(session, on) {
                    cx.notify();
                }
            });
            // Cancel safety: `changed` is not cancelled; the task ends with
            // the session's transport.
            let next = cx.update(|cx| {
                spawn_tokio(cx, async move { rx.changed().await.is_ok().then_some(rx) })
            });
            let Ok(Some(back)) = next.await else {
                return;
            };
            rx = back;
        }
    })
    .detach();
}

/// Follows the client's call status into the view models (the voice
/// panel and the user's own speaking ring) until the client stops.
fn watch_call(client: &ClientHandle, models: &Entity<ViewModels>, cx: &mut App) {
    let mut rx = client.call_status();
    let first = rx.borrow().clone();
    let mut noted = CallNotes {
        events: client.event_log(),
        last: CallPhase::Left,
    };
    noted.note(&first);
    models.update(cx, |m, cx| {
        m.set_call_status(first, std::time::Instant::now(), cx);
    });
    let models = models.downgrade();
    cx.spawn(async move |cx| {
        loop {
            let next = cx.update(|cx| {
                spawn_tokio(cx, async move {
                    let open = rx.changed().await.is_ok();
                    let status: CallStatus = rx.borrow_and_update().clone();
                    (rx, open, status)
                })
            });
            let Ok((back, open, status)) = next.await else {
                return;
            };
            rx = back;
            noted.note(&status);
            let Some(models) = models.upgrade() else {
                return;
            };
            models.update(cx, |m, cx| {
                m.set_call_status(status, std::time::Instant::now(), cx);
            });
            if !open {
                return;
            }
        }
    })
    .detach();
}

/// How long after the start the link handler is looked at.
const REGISTER_AFTER: std::time::Duration = std::time::Duration::from_secs(3);

/// Serves later launches (design note section 2) and, in release builds,
/// registers this binary as the `owncord-next://` handler a little later.
/// Runs inside the runtime's context.
fn serve_later_launches(lock: &InstanceLock, events: os::PlatformEventSender, cx: &mut App) {
    match lock.serve(os::instance_handler(events)) {
        Ok(server) => {
            // Every quit path, not only the app's own requests.
            let switch = server.shutdown_switch();
            Quit::on_start(cx, move || switch.begin_shutdown());
            cx.set_global(InstanceListener(server));
        }
        Err(e) => tracing::warn!(error = %e, "later launches will not reach this instance"),
    }
    if cfg!(debug_assertions) {
        return;
    }
    if let Ok(exe) = std::env::current_exe() {
        // detached: ends by itself; without it the next start repairs the entry.
        tokio::task::spawn_blocking(os::repair_login_entry);
        // detached: ends by itself; without it the next start registers the handler.
        tokio::spawn(async move {
            // The desktop's tool for it is a slow script: not beside the
            // first window.
            tokio::time::sleep(REGISTER_AFTER).await;
            match os::register_link_handler(&exe).await {
                Ok(r) => tracing::debug!(?r, "link handler registration"),
                Err(e) => tracing::warn!(error = %e, "could not register the link handler"),
            }
        });
    }
}

/// The watchdog's action (section 3.6 step 6).
#[expect(clippy::exit, reason = "the orderly way out hangs")]
fn exit_after_hang() {
    tracing::error!("shutdown did not finish in time; exiting");
    #[expect(
        clippy::disallowed_methods,
        reason = "the last thing this process does; the log has its own writer thread"
    )]
    std::thread::sleep(crate::logging::FLUSH);
    std::process::exit(1);
}

/// Wires the quit path (section 3.6): closing the last window without a
/// live tray (D-42) quits through the bridge's shutdown sequence, which runs the client's shutdown
/// (step 2, then `sign_ins`, the log out of what was not to be remembered,
/// in what is left of its budget), the persist stop (step 3: `persist`, which flushes the voice
/// peer pins before it stops the writer) and the runtime's shutdown
/// (step 5) before GPUI quits; `on_hang` is the watchdog's action (step 6).
/// GPUI's own quit handlers get 200 ms (G-131), so the sequence runs before
/// `App::quit`, not inside its handler.
pub fn install_quit(
    client: ClientHandle,
    sign_ins: owncord_bridge::StepFuture,
    persist: owncord_bridge::StepFuture,
    on_hang: Box<dyn FnOnce() + Send>,
    cx: &mut App,
) {
    Quit::install(
        cx,
        ShutdownPlan::default(),
        QuitSteps {
            client: Box::new(move |budget| {
                Box::pin(async move {
                    let start = tokio::time::Instant::now();
                    let report = client.shutdown_within(budget).await;
                    if report.aborted {
                        tracing::warn!(?report, "shutdown cut a teardown at its deadline");
                    }
                    let left = budget.saturating_sub(start.elapsed());
                    if tokio::time::timeout(left, sign_ins).await.is_err() {
                        tracing::warn!("a server did not answer the log out at quit");
                    }
                })
            }),
            persist,
            on_hang,
        },
    );
    // `window_closed` alone decides what the last window's close does; by
    // itself GPUI would quit, also with the app meant to stay in the tray.
    cx.set_quit_mode(gpui::QuitMode::Explicit);
    cx.on_window_closed(crate::platform::window_closed).detach();
    let terminated = spawn_tokio(cx, os::terminate_requested());
    cx.spawn(async move |cx| {
        if terminated.await.is_ok() {
            cx.update(Quit::request);
        }
    })
    .detach();
}

/// Close-to-tray (D-42) closes the window; Open builds it again over the same
/// view models. The first window of a start in the tray opens this way too.
fn keep_reopening(
    size: Size<gpui::Pixels>,
    models: &Entity<ViewModels>,
    registry: &Rc<DestinationRegistry>,
    notices: &Rc<[gpui::AnyView]>,
    cx: &mut App,
) {
    let (m, r, n) = (models.clone(), Rc::clone(registry), Rc::clone(notices));
    cx.set_global(ReopenMain(Rc::new(move |cx| {
        if !crate::platform::running(cx) {
            return;
        }
        MainWindow::opening(cx);
        crate::graphics::try_card(cx);
        let opened = open_shell(&m, &r, &n, size, cx);
        cx.spawn(async move |cx| {
            let opened = opened.await;
            if let Err(e) = &opened {
                tracing::error!(error = %e, "the main window did not open again");
            }
            cx.update(|cx| {
                let window = opened.ok().map(|(w, _)| w);
                if !crate::platform::running(cx) {
                    // Quit started meanwhile: this window goes too.
                    if let Some(w) = window {
                        let _ = w.update(cx, |_, window, _| window.remove_window());
                    }
                    return;
                }
                MainWindow::opened(window, cx);
                if let Some(w) = window {
                    w.update(cx, |_, window, cx| {
                        crate::graphics::watch_first_frame(window, cx);
                    })
                    .ok();
                }
            });
        })
        .detach();
    })));
}

fn open_main_window(
    config: RunConfig,
    models: Entity<ViewModels>,
    registry: Rc<DestinationRegistry>,
    notices: Rc<[gpui::AnyView]>,
    client: ClientHandle,
    logs: Option<PathBuf>,
    cx: &mut App,
) {
    MainWindow::opening(cx);
    let opened = open_shell(&models, &registry, &notices, config.window_size, cx);
    let on_started = config.on_started;
    cx.spawn(async move |cx| {
        let opened = opened.await;
        let window = match opened {
            Ok((window, _)) => window,
            Err(e) => {
                tracing::error!(error = %e, "the main window did not open");
                let reason = Text::new(Key::StartNoWindow).resolve();
                // It waits for the user, so not on the UI thread.
                cx.background_executor()
                    .spawn(async move { crate::failure::show(&reason, logs.as_deref()) })
                    .await;
                cx.update(Quit::request);
                return;
            }
        };
        cx.update(|cx| MainWindow::opened(Some(window), cx));
        window
            .update(cx, |_, window, cx| {
                crate::graphics::watch_first_frame(window, cx);
            })
            .ok();
        if let Some(f) = on_started {
            cx.update(|cx| f(Started { client, models }, cx));
        }
    })
    .detach();
}

fn open_shell(
    models: &Entity<ViewModels>,
    registry: &Rc<DestinationRegistry>,
    notices: &Rc<[gpui::AnyView]>,
    size: Size<gpui::Pixels>,
    cx: &mut App,
) -> Task<gpui::Result<(gpui::AnyWindowHandle, Entity<AppShell>)>> {
    let saved = models.read(cx).layout.read(cx).window();
    let (place, display_id) = crate::window_place::opening(saved, size, MIN_WINDOW, cx);
    let options = WindowOptions {
        window_bounds: Some(place),
        display_id,
        window_min_size: Some(MIN_WINDOW),
        app_id: Some(os::APP_ID.to_owned()),
        ..owncord_ui::chrome::window_options()
    };
    let (m, registry, notices) = (models.clone(), Rc::clone(registry), Rc::clone(notices));
    owncord_ui::kit::open_window(options, cx, move |window, cx| {
        owncord_ui::chrome::request_client_decorations(window);
        window.set_window_title(&Text::new(Key::TrayTooltip).resolve());
        cx.new(|cx| {
            crate::appearance::follow_os(window, cx);
            crate::health::follow_window(window, cx);
            crate::window_place::follow(&m, window, cx);
            crate::time_format::follow_zone(&m, window, cx);
            crate::platform::watch_focus(window, cx);
            AppShell::new(m, registry, window, cx).with_notices(notices)
        })
    })
}

/// Shows the tray icon once the runtime runs (design note section 4). The
/// app keeps running without one.
fn start_tray(events: os::PlatformEventSender, cx: &mut App) {
    let menu = os::TrayModel::default().menu(&crate::tray::text());
    let icon = os::TrayIcon {
        width: 32,
        height: 32,
        rgba: TRAY_ICON.to_vec(),
    };
    match os::SystemTray::start(os::APP_ID, os::DISPLAY_NAME, &icon, &menu, events) {
        os::TrayStart::Ready(Some(tray)) => crate::platform::set_tray(tray, cx),
        os::TrayStart::Ready(None) => {}
        #[cfg(target_os = "linux")]
        os::TrayStart::Later(start) => {
            let started = spawn_tokio(cx, start);
            cx.spawn(async move |cx| {
                if let Ok(Some(tray)) = started.await {
                    cx.update(|cx| crate::platform::set_tray(tray, cx));
                }
            })
            .detach();
        }
    }
}

/// Connects to the OS notification service and swaps it in for the silent
/// notifier. The app keeps running without one.
fn start_notifier(events: os::PlatformEventSender, cx: &mut App) {
    let options = os::NotifyOptions {
        app_name: os::DISPLAY_NAME.to_owned(),
        app_id: os::APP_ID.to_owned(),
        open_label: alerts::open_label(),
    };
    let started = spawn_tokio(cx, os::SystemNotifier::start(options, events));
    cx.spawn(async move |cx| {
        if let Ok(Some(notifier)) = started.await {
            cx.update(|cx| alerts::set_notifier(Arc::new(notifier), cx));
        }
    })
    .detach();
}

/// The current client's icon as RGBA8 (assets/README.md).
const TRAY_ICON: &[u8; 32 * 32 * 4] = include_bytes!("../assets/icon-32.rgba");

#[cfg(test)]
mod tests {
    use owncord_client::types::{DeltaSink as _, SessionId, SharedAccumulator, WindowKey};
    use owncord_viewmodel::{TimeZone, fixtures};

    use super::*;

    /// The pump the app starts, kept only by `AppTasks`, applies a group
    /// pushed after the code that started it returned.
    #[gpui::test]
    fn the_pump_kept_for_the_app_lifetime_delivers_deltas(cx: &mut gpui::TestAppContext) {
        let wake = Arc::new(Wake::new());
        let w = Arc::clone(&wake);
        let deltas = Arc::new(SharedAccumulator::new(move || w.wake()));
        let models = cx.update(|cx| {
            let m = cx.new(|cx| ViewModels::new(cx, TimeZone::UTC, Rc::new(|_| {})));
            let pump = start_pump(&m, Arc::clone(&deltas), wake, |_| {}, cx);
            keep_for_app_lifetime(vec![pump], Vec::new(), cx);
            m
        });
        cx.run_until_parked();
        let session = SessionId::new(1).unwrap();
        deltas.push(fixtures::ready(session, 5));
        cx.run_until_parked();
        cx.update(|cx| {
            let general =
                WindowKey(owncord_client::types::ChannelId::new(fixtures::GENERAL).unwrap());
            let window = models.update(cx, |m, cx| m.window(general, cx));
            assert_eq!(window.read(cx).len(), 5);
            assert_eq!(
                models.read(cx).shown_tree().read(cx).text_channels().len(),
                4
            );
        });
    }
}
