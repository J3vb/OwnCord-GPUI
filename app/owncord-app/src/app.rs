//! Start-up and wiring (section 3.1, 3.6): the runtime, the client, the
//! view models and their pump, the features' destinations, the main window
//! and shutdown.

mod follow;
pub mod quit;
mod screens;
mod services;

use std::rc::Rc;
use std::sync::Arc;

use feat_settings::{
    KeptSecret, SettingsActions, Shortcuts, SignInNotice, WhatsNew, bad_ending::BadEnding,
};
use gpui::{App, AppContext as _, Entity, Size, Task, px, size};
use owncord_bridge::{Quit, RuntimeSlot, Tokio, Wake};
use owncord_client::event_log::{Event, EventLog};
use owncord_client::last_run::{LeftRun, RunWatch};
use owncord_client::platform::{self as os, InstanceLock, InstanceRequest, PlatformEvent};
use owncord_client::types::WindowKey;
use owncord_client::{ClientHandle, PersistRoot, Persistence};
use owncord_viewmodel::{Layout, NotifyLevels, ViewModels, start_pump};

use crate::actions::chat::ClientChat;
use crate::actions::connect::ClientConnect;
use crate::actions::settings::ClientSettings;
use crate::alerts::{self, start_notifier};
use crate::app::follow::{follow_event_switch, publish_navigation};
use crate::app::quit::{exit_after_hang, install_quit, serve_later_launches};
use crate::app::screens::destinations;
use crate::desktop::links::JumpTo;
use crate::desktop::tray::start_tray;
use crate::process::logging::Logs;
use crate::voice::status::watch_call;
use crate::window::main::{MainWindow, keep_reopening, open_main_window};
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
    let card = crate::window::graphics::pick(&handle.settings(), &persistence);
    // The tray belongs to a real run, not to tests or measurements.
    let with_tray = serving.is_some();
    let hidden =
        with_tray && crate::window::main::starts_hidden(config.at_login, &handle.settings());
    if hidden {
        card.wait_for_window();
    }
    owncord_ui::kit::application().run(move |cx| {
        owncord_ui::init(cx);
        cx.set_global(card);
        owncord_services::init_themes(Arc::clone(&persistence.themes), cx);
        crate::follow::theme_keep::init(cx);
        let mut tasks = vec![
            crate::follow::appearance::follow(handle.settings(), cx),
            crate::follow::notifications::follow(handle.settings(), cx),
            crate::process::logging::follow(logs.clone(), &handle.settings(), cx),
            follow_event_switch(&handle.settings(), Arc::clone(&history), cx),
        ];
        crate::window::main::read_settings_from(handle.settings(), cx);
        history.record(Event::Started {
            version: env!("CARGO_PKG_VERSION"),
            os: std::env::consts::OS,
        });
        let health = crate::process::health::start(
            Arc::clone(&history),
            logs.errors.clone(),
            run.clone(),
            cx,
        );
        Tokio::init(cx, slot);
        let (models, followed) = services::start(&handle, &persistence, &logs, left, cx);
        tasks.extend(followed);
        alerts::install_silent(cx);
        let (queue, weak) = (handle.alerts(), models.downgrade());
        // A queued alert wakes the pump too; draining after the turn finds
        // the view models holding that turn's deltas.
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
        watchers.push(crate::follow::notifications::end_mutes(&levels, cx));
        watchers.push(ViewModels::follow_levels(&models, cx));
        watchers.push(ViewModels::follow_layout(&models, cx));
        tasks.push(watch_call(&handle, &models, cx));
        crate::voice::notices::follow(&handle, &models, cx);
        // Before any call: the first join starts with them.
        let voice_client = handle.clone();
        let (saved_controls, own_controls) = crate::voice::saved_controls::keep(
            handle.settings(),
            &models,
            move |control| match control {
                owncord_viewmodel::VoiceControl::Mute(on) => voice_client.set_voice_muted(on),
                owncord_viewmodel::VoiceControl::Deafen(on) => voice_client.set_voice_deafened(on),
            },
            cx,
        );
        tasks.push(saved_controls);
        watchers.push(own_controls);
        watchers.push(crate::alerts::sounds::install(
            Arc::new(crate::voice::SoundDevice::default()),
            handle.settings(),
            {
                let handle = handle.clone();
                Rc::new(move |session| handle.has_session(session))
            },
            &models,
            cx,
        ));
        watchers.push(crate::voice::dm_alerts::install(
            &handle.settings(),
            &models,
            cx,
        ));
        let save_notice = persistence
            .disk()
            .map(|(_, writer)| crate::follow::save_notice::follow(writer.unsaved(), cx));
        let connect = ClientConnect::new(handle.clone(), &persistence);
        let settings: Rc<dyn SettingsActions> = Rc::new(ClientSettings {
            client: handle.clone(),
            connect: connect.clone(),
            models: models.downgrade(),
            logs: logs.clone(),
        });
        let chat = Rc::new(ClientChat {
            client: handle.clone(),
            connect: connect.clone(),
            models: models.downgrade(),
        });
        let profiles = feat_profiles::start(models.clone(), Rc::clone(&chat) as _, cx);
        let call_card = cx.new(|cx| CallCard::new(models.clone(), chat, cx));
        watchers.push(crate::voice::ring_keys::start(
            call_card.clone(),
            models.clone(),
            cx,
        ));
        crate::actions::moderation::start_notices(&handle, &models, cx);
        let updating = crate::actions::updates::start(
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
            crate::follow::theme_keep::KeepTheme::new(cx).into(),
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
            history.flush(crate::process::logging::FLUSH);
        });
        let (key_changes, key_calls) = crate::voice::shortcuts::start(handle.clone(), &models, cx);
        watchers.push(key_calls);
        tasks.extend([pump, key_changes, health]);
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
            tasks.push(crate::voice::shortcuts::system::start_global(cx));
        }
        let (dispatch, pending) = crate::desktop::dispatch(events, models.clone(), cx);
        watchers.push(pending);
        if with_tray {
            crate::desktop::tray_words::install(
                handle.clone(),
                models.downgrade(),
                logs.dir.clone(),
                cx,
            );
            // Before the tray starts: its icon shows the count this keeps.
            watchers.push(crate::desktop::tray::watch_unread(
                &models,
                crate::desktop::tray_words::text(),
                cx,
            ));
        }
        let ([idle_poll, idle_voice], idle_keys) = crate::desktop::idle::start(handle.clone(), cx);
        watchers.push(idle_keys);
        tasks.extend([dispatch, idle_poll, idle_voice]);
        keep_for_app_lifetime(tasks, watchers, cx);
        if let Some(first) = first_event.filter(|e| *e != PlatformEvent::Activate) {
            events_tx.offer(first);
        }
        keep_reopening(config.window_size, &models, &registry, &notices, cx);
        let jumper = handle.clone();
        cx.set_global(JumpTo(Rc::new(move |session, channel, message, _| {
            if let Err(e) = jumper.jump_to_message(session, WindowKey(channel), message) {
                tracing::debug!(error = %e, "jump not asked for");
            }
        })));
        cx.set_global(MainWindow::default());
        if hidden {
            crate::window::main::start_hidden(cx);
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

#[cfg(test)]
mod tests;
