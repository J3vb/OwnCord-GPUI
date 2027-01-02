//! The steps of the start once GPUI runs. Each reads what the ones before it
//! put in place, so they stand here in the order `run` takes them.

use std::rc::Rc;
use std::sync::Arc;

use feat_chat::CallCard;
use feat_settings::{
    KeptSecret, SettingsActions, Shortcuts, SignInNotice, WhatsNew, bad_ending::BadEnding,
};
use gpui::{AnyView, App, AppContext as _, Entity, Subscription, Task};
use owncord_bridge::{Quit, Wake, spawn_tokio};
use owncord_client::event_log::{Event, EventLog};
use owncord_client::flow::SignInSteps;
use owncord_client::last_run::{LeftRun, RunWatch};
use owncord_client::platform::{InstanceLock, PlatformEventSender, PlatformEvents};
use owncord_client::{ClientHandle, Persistence};
use owncord_ui::DestinationRegistry;
use owncord_viewmodel::{Layout, NotifyLevels, ViewModels, start_pump};

use crate::actions::chat::ClientChat;
use crate::actions::connect::ClientConnect;
use crate::actions::settings::ClientSettings;
use crate::alerts;
use crate::app::follow::{follow_event_switch, publish_navigation};
use crate::app::quit::{exit_after_hang, install_quit, serve_later_launches};
use crate::app::screens::destinations;
use crate::app::services;
use crate::process::logging::Logs;
use crate::voice::status::watch_call;
use crate::window::graphics::Card;

/// What the steps share, made before GPUI runs.
pub(super) struct Base {
    pub(super) client: ClientHandle,
    pub(super) persistence: Persistence,
    pub(super) logs: Logs,
    history: Arc<EventLog>,
    /// The watch over this run; none in tests and measurements.
    run: Option<RunWatch>,
    /// Signs in instead of the app's own flow (measurements).
    pub(super) sign_in: Option<Arc<dyn SignInSteps>>,
}

impl Base {
    /// `client` writes its event log beside `logs` from now on.
    pub(super) fn new(
        client: ClientHandle,
        persistence: Persistence,
        logs: Logs,
        run: Option<RunWatch>,
    ) -> Self {
        let history = Arc::new(EventLog::new(logs.dir.as_deref()));
        client.set_event_log(Arc::clone(&history));
        Self {
            client,
            persistence,
            logs,
            history,
            run,
            sign_in: None,
        }
    }
}

/// What has to live as long as the app.
#[derive(Default)]
pub(super) struct Keep {
    pub(super) tasks: Vec<Task<()>>,
    pub(super) watchers: Vec<Subscription>,
}

/// Puts the saved settings in effect and starts the logs and the watch over
/// the app's health.
pub(super) fn settings(base: &Base, card: Card, keep: &mut Keep, cx: &mut App) {
    let settings = || base.client.settings();
    owncord_ui::init(cx);
    owncord_ui::Theme::set_touch(cfg!(target_os = "ios"), cx);
    cx.set_global(card);
    owncord_services::init_themes(Arc::clone(&base.persistence.themes), cx);
    crate::follow::theme_keep::init(cx);
    keep.tasks.extend([
        crate::follow::appearance::follow(settings(), cx),
        crate::follow::notifications::follow(settings(), cx),
        crate::process::logging::follow(base.logs.clone(), &settings(), cx),
        follow_event_switch(&settings(), Arc::clone(&base.history), cx),
    ]);
    crate::window::main::read_settings_from(settings(), cx);
    base.history.record(Event::Started {
        version: env!("CARGO_PKG_VERSION"),
        os: std::env::consts::OS,
    });
    keep.tasks.push(crate::process::health::start(
        base.client.clone(),
        Arc::clone(&base.history),
        base.logs.errors.clone(),
        base.run.clone(),
        cx,
    ));
}

/// Builds the view models over the services, with the pump that feeds them,
/// what they publish and what was saved of them.
pub(super) fn models(
    base: &Base,
    left: Option<Option<LeftRun>>,
    wake: Arc<Wake>,
    keep: &mut Keep,
    cx: &mut App,
) -> Entity<ViewModels> {
    let (client, persistence) = (&base.client, &base.persistence);
    let (models, followed) = services::start(client, persistence, &base.logs, left, cx);
    keep.tasks.extend(followed);
    alerts::install_silent(cx);
    let (queue, weak) = (client.alerts(), models.downgrade());
    // A queued alert wakes the pump too; draining once no deltas are
    // left over finds the view models holding what it is about.
    let drain = move |cx: &mut App| {
        if let Some(models) = weak.upgrade() {
            alerts::drain(&queue, &models, cx);
        }
    };
    let pump = start_pump(&models, client.deltas(), wake, drain, cx);
    keep.tasks.push(pump);
    keep.watchers
        .extend(publish_navigation(&models, client, cx));
    let levels = models.read(cx).notify_levels.clone();
    let (choices, settings) = (Arc::clone(&persistence.notify_choices), client.settings());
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
    keep.watchers.extend([
        crate::follow::notifications::end_mutes(&levels, cx),
        ViewModels::follow_levels(&models, cx),
        ViewModels::follow_layout(&models, cx),
    ]);
    crate::follow::server_choices::follow(&models, cx);
    models
}

/// Starts what goes with a call: its status and notices, the saved mute and
/// deafen, the sounds and the ring.
pub(super) fn calls(base: &Base, models: &Entity<ViewModels>, keep: &mut Keep, cx: &mut App) {
    let client = &base.client;
    keep.tasks.push(watch_call(client, models, cx));
    crate::voice::notices::follow(client, models, cx);
    // Before any call: the first join starts with them.
    let voice_client = client.clone();
    let (saved_controls, own_controls) = crate::voice::saved_controls::keep(
        client.settings(),
        models,
        move |control| crate::voice::set_control(&voice_client, control),
        cx,
    );
    keep.tasks.push(saved_controls);
    keep.watchers.push(own_controls);
    keep.watchers.push(crate::alerts::sounds::install(
        Arc::new(crate::voice::SoundDevice::default()),
        client.settings(),
        {
            let client = client.clone();
            Rc::new(move |session| client.has_session(session))
        },
        models,
        cx,
    ));
    keep.watchers.push(crate::voice::dm_alerts::install(
        &client.settings(),
        models,
        cx,
    ));
}

/// The features' actions over the client.
pub(super) struct Actions {
    pub(super) connect: ClientConnect,
    settings: Rc<dyn SettingsActions>,
    chat: Rc<ClientChat>,
}

/// Builds the actions, and says when a change is not saved.
pub(super) fn actions(
    base: &Base,
    models: &Entity<ViewModels>,
    keep: &mut Keep,
    cx: &mut App,
) -> Actions {
    let persistence = &base.persistence;
    keep.watchers.extend(crate::follow::saved_files::follow(
        persistence.problems(),
        models,
        cx,
    ));
    let mut unsaved = vec![base.client.unsent_unwritten()];
    unsaved.extend(persistence.disk().map(|(_, writer)| writer.unsaved()));
    keep.tasks
        .extend(crate::follow::save_notice::follow(unsaved, cx));
    let connect = ClientConnect::new(base.client.clone(), &base.persistence, base.sign_in.clone())
        .arranging(&models.read(cx).layout.clone());
    let settings = Rc::new(ClientSettings {
        client: base.client.clone(),
        connect: connect.clone(),
        models: models.downgrade(),
        logs: base.logs.clone(),
    });
    let chat = Rc::new(ClientChat {
        client: base.client.clone(),
        connect: connect.clone(),
        models: models.downgrade(),
    });
    Actions {
        connect,
        settings,
        chat,
    }
}

/// Builds what lies over every screen: the call's card, the profiles and the
/// app's own notices.
pub(super) fn notices(
    base: &Base,
    models: &Entity<ViewModels>,
    actions: &Actions,
    keep: &mut Keep,
    cx: &mut App,
) -> Rc<[AnyView]> {
    let (client, settings) = (&base.client, &actions.settings);
    let profiles = feat_profiles::init(models.clone(), Rc::clone(&actions.chat) as _, cx);
    let call_card = cx.new(|cx| CallCard::new(models.clone(), Rc::clone(&actions.chat) as _, cx));
    keep.watchers.push(crate::voice::ring_keys::start(
        call_card.clone(),
        models.clone(),
        cx,
    ));
    crate::actions::moderation::start_notices(client, models, cx);
    let updating = crate::actions::updates::start(
        base.persistence.disk().map(|(paths, _)| paths),
        Arc::clone(&base.persistence.profiles),
        client.settings(),
        models,
        cx,
    );
    SignInNotice::start(models.clone(), Rc::clone(settings), cx);
    let mut notices = vec![
        call_card.into(),
        profiles.into(),
        Shortcuts::start(models, Rc::clone(settings), cx).into(),
        WhatsNew::start(
            env!("CARGO_PKG_VERSION"),
            feat_settings::release_notes::bundled(),
            client.settings(),
            models.clone(),
            cx,
        )
        .into(),
        KeptSecret::install(cx).into(),
        BadEnding::start(models.clone(), cx).into(),
        crate::follow::theme_keep::KeepTheme::new(cx).into(),
    ];
    if let Some(updating) = updating {
        keep.tasks.push(updating.task);
        keep.watchers.push(updating.signed_in);
        notices.push(updating.notice);
    }
    notices.into()
}

/// Builds the screens the main window goes to.
pub(super) fn screens(
    base: &Base,
    models: &Entity<ViewModels>,
    actions: &Actions,
    cx: &mut App,
) -> Rc<DestinationRegistry> {
    let (connect, settings) = (actions.connect.clone(), Rc::clone(&actions.settings));
    Rc::new(destinations(models, &base.client, connect, settings, cx))
}

/// Wires what a quit does, the end of the run and its event log included.
pub(super) fn quit_path(base: &Base, connect: ClientConnect, cx: &mut App) {
    install_quit(
        base.client.clone(),
        Box::pin(async move { connect.end_run_sessions().await }),
        Box::pin(base.persistence.stop()),
        Box::new(exit_after_hang),
        cx,
    );
    let (run, history) = (base.run.clone(), Arc::clone(&base.history));
    Quit::on_start(cx, move || {
        if let Some(run) = &run {
            run.ended();
        }
        history.record(Event::Quit);
        history.flush(crate::process::logging::FLUSH);
    });
}

/// Starts the shortcuts of our own windows.
pub(super) fn shortcuts(base: &Base, models: &Entity<ViewModels>, keep: &mut Keep, cx: &mut App) {
    let (changes, calls) = crate::voice::shortcuts::start(base.client.clone(), models, cx);
    keep.watchers.push(calls);
    keep.tasks.push(changes);
    // The screens are built: their first keys are bound.
    keep.tasks
        .extend(crate::follow::keys::follow(&base.client.settings(), cx));
}

/// Answers later launches, and hears the shortcuts outside our windows.
pub(super) fn later_launches(
    lock: &InstanceLock,
    rt: &tokio::runtime::Handle,
    events: PlatformEventSender,
    keep: &mut Keep,
    cx: &mut App,
) {
    let _enter = rt.enter();
    serve_later_launches(lock, events, cx);
    // Other apps' key presses belong to a real run only.
    (keep.tasks).push(crate::voice::shortcuts::system::start_global(cx));
}

/// Takes the desktop's `events` in, and keeps the tray's words, the unread
/// count and the idle status up to date.
pub(super) fn desktop(
    base: &Base,
    models: &Entity<ViewModels>,
    events: PlatformEvents,
    with_tray: bool,
    keep: &mut Keep,
    cx: &mut App,
) {
    let (dispatch, pending) = crate::desktop::dispatch(events, models.clone(), cx);
    keep.watchers.push(pending);
    if with_tray {
        crate::desktop::tray_words::install(
            base.client.clone(),
            models.downgrade(),
            base.logs.dir.clone(),
            cx,
        );
        // Before the tray starts: its icon shows the count this keeps.
        keep.watchers.push(crate::desktop::tray::watch_unread(
            models,
            crate::desktop::tray_words::text(),
            cx,
        ));
        #[cfg(target_os = "ios")]
        crate::alerts::permission::ask_after_sign_in(
            models,
            || {
                owncord_client::platform::ask_for_notifications();
            },
            cx,
        );
    }
    let ([idle_poll, idle_voice], idle_keys) = crate::desktop::idle::start(base.client.clone(), cx);
    keep.watchers.push(idle_keys);
    let network = spawn_tokio(cx, base.client.clone().follow_network());
    let network = cx.spawn(async move |_| {
        network.await.ok();
    });
    keep.tasks
        .extend([dispatch, idle_poll, idle_voice, network]);
}
