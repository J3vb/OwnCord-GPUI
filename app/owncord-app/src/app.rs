//! Start-up and wiring (section 3.1, 3.6): the runtime, the client, the
//! view models and their pump, the features' destinations, the main window
//! and shutdown.

mod follow;
pub mod quit;
mod screens;
mod services;
mod start;

use std::sync::Arc;

use gpui::{App, Entity, Size, Task, px, size};
use owncord_bridge::{RuntimeSlot, Tokio, Wake};
use owncord_client::flow::SignInSteps;
use owncord_client::last_run::{LeftRun, RunWatch};
use owncord_client::platform::{self as os, InstanceLock, InstanceRequest, PlatformEvent};
use owncord_client::{Client, ClientHandle, PersistRoot, Persistence};
use owncord_viewmodel::ViewModels;

#[cfg(not(target_os = "ios"))]
use crate::alerts::start_notifier;
use crate::app::start::{Base, Keep};
use crate::desktop::thread_links::set_jumps;
use crate::desktop::tray::start_tray;
use crate::process::logging::Logs;
use crate::window::main::{keep_reopening, open_main_window};

/// Called once the main window is open.
pub type OnStarted = Box<dyn FnOnce(Started, &mut App)>;

/// What `run` needs besides defaults.
pub struct RunConfig {
    /// The main window's size.
    pub window_size: Size<gpui::Pixels>,
    /// Called once the window is open (measurements, screenshots).
    pub on_started: Option<OnStarted>,
    /// The single-instance lock this process holds and its own launch request
    /// (`docs/architecture/platform.md` section 2); none in tests.
    pub instance: Option<(Arc<InstanceLock>, InstanceRequest)>,
    /// The system started the app at login, not the user.
    pub at_login: bool,
    /// Where pins and saved servers are kept; `None` keeps them in memory.
    pub persist: Option<PersistRoot>,
    /// The installed log; by default none is written (tests, measurements).
    pub logs: Logs,
    /// The watch over this run, and the last run when it did not come to
    /// its end (D-353); none in tests.
    pub run: Option<(RunWatch, Option<LeftRun>)>,
    /// Signs in instead of the app's own flow (measurements).
    pub sign_in: Option<Arc<dyn SignInSteps>>,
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
            sign_in: None,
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
    let (client, persistence) = start_client(&slot, &wake, config.persist.as_ref())?;
    let (run, left) = config.run.take().unzip();
    let mut base = Base::new(
        client.handle(),
        persistence,
        std::mem::take(&mut config.logs),
        run,
    );
    base.sign_in = config.sign_in.take();
    let (events_tx, events) = os::platform_events();
    let first_event = instance.as_ref().map(|(_, req)| os::event_for(&req.launch));
    let serving = instance.map(|(lock, _)| lock).zip(slot.handle());
    let card = crate::window::graphics::pick(&base.client.settings(), &base.persistence);
    // The tray belongs to a real run, not to tests or measurements.
    let with_tray = serving.is_some();
    let hidden =
        with_tray && crate::window::main::starts_hidden(config.at_login, &base.client.settings());
    if hidden {
        card.wait_for_window();
    }
    let app = owncord_ui::kit::application();
    app.on_open_urls(crate::desktop::links::given_by_the_system(
        events_tx.clone(),
    ));
    #[cfg(target_os = "ios")]
    let notifier = with_tray.then(|| crate::alerts::listening_notifier(events_tx.clone()));
    app.run(move |cx| {
        let mut keep = Keep::default();
        start::settings(&base, card, &mut keep, cx);
        Tokio::init(cx, slot);
        let models = start::models(&base, left, wake, &mut keep, cx);
        start::calls(&base, &models, &mut keep, cx);
        let actions = start::actions(&base, &models, &mut keep, cx);
        let notices = start::notices(&base, &models, &actions, &mut keep, cx);
        if hidden {
            tracing::info!("started at login: the window waits in the tray");
        }
        let registry = start::screens(&base, &models, &actions, cx);
        start::quit_path(&base, actions.connect, cx);
        start::shortcuts(&base, &models, &mut keep, cx);
        if let Some((lock, rt)) = serving {
            start::later_launches(&lock, &rt, events_tx.clone(), &mut keep, cx);
        }
        start::desktop(&base, &models, events, with_tray, &mut keep, cx);
        keep_for_app_lifetime(keep.tasks, keep.watchers, cx);
        if let Some(first) = first_event.filter(|e| *e != PlatformEvent::Activate) {
            events_tx.offer(first);
        }
        keep_reopening(config.window_size, &models, &registry, &notices, cx);
        set_jumps(&base.client, cx);
        if hidden {
            crate::window::main::start_hidden(cx);
        } else {
            let (client, logs) = (base.client, base.logs.dir);
            open_main_window(config, models, registry, notices, client, logs, cx);
        }
        if with_tray {
            start_tray(events_tx.clone(), cx);
            #[cfg(not(target_os = "ios"))]
            start_notifier(events_tx.clone(), cx);
        }
        #[cfg(target_os = "ios")]
        if let Some(notifier) = notifier {
            crate::alerts::set_notifier(notifier, cx);
        }
    });
    // Keep the client (and its output router) alive for the whole run.
    drop(client);
    Ok(())
}

/// Opens the saved files and starts the client over them, inside the runtime.
fn start_client(
    slot: &RuntimeSlot,
    wake: &Arc<Wake>,
    persist: Option<&PersistRoot>,
) -> Result<(Client, Persistence), StartError> {
    let rt = slot
        .handle()
        .ok_or(owncord_client::ClientError::NoRuntime)?;
    let _enter = rt.enter();
    let persistence = match persist {
        Some(root) => Persistence::open(root),
        None => Persistence::in_memory(),
    };
    // The LiveKit engine and its signalling clients, before any join;
    // nothing media-related starts until the first call (D-59).
    let w = Arc::clone(wake);
    let client = crate::voice::start_client(Arc::clone(&persistence.pins), move || w.wake())?;
    client
        .handle()
        .set_peer_pins(Arc::clone(&persistence.peer_pins));
    client
        .handle()
        .set_peer_volumes(Arc::clone(&persistence.peer_volumes));
    persistence.attach_settings(&client.handle().settings());
    Ok((client, persistence))
}

#[cfg(test)]
mod tests;
