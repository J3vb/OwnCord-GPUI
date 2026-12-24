//! Global keys on Wayland, through the GlobalShortcuts portal
//! (`org.freedesktop.portal.GlobalShortcuts`) with ashpd.
//!
//! One task holds one portal session. A new session lists what the desktop
//! kept from an earlier run; binding is only done when the user asks, as
//! GNOME and KDE show a dialog for it. When the portal goes away the key
//! that is down goes up, and the task connects again, less and less often.
//! What an event means is decided by [`Keys`], which knows no bus.
//! Copied in part from J3vb/OwnCord (AGPL-3.0)
//! `Client/src-tauri/src/portal_shortcuts.rs`.

use std::time::Duration;

use ashpd::desktop::ResponseError;
use ashpd::desktop::global_shortcuts::GlobalShortcuts;
use futures_util::StreamExt as _;
use futures_util::future::{BoxFuture, FutureExt as _};
use tokio::sync::{mpsc, oneshot, watch};

mod keys;

use super::{Backend, BindError, Held, KeysStatus, ShortcutNames, Sink, Watched};
use keys::{Keys, PORTAL, pairs, shortcuts};

/// The longest wait for an answer the portal gives without the user (a
/// portal that is not running yet is started by the first call).
const CALL_TIMEOUT: Duration = Duration::from_secs(5);
/// The bind dialog is the user's to read.
const BIND_TIMEOUT: Duration = Duration::from_secs(300);
/// The first and the longest wait before connecting again.
const RETRY_FIRST: Duration = Duration::from_secs(2);
const RETRY_LONGEST: Duration = Duration::from_secs(60);
/// A session that held this long was a good one: the next wait is short.
const GOOD_SESSION: Duration = Duration::from_secs(60);

type Answer = oneshot::Sender<Result<(), BindError>>;

enum Command {
    Bind(Watched, Answer),
    Configure(Answer),
}

/// The portal task; it ends when this is dropped.
pub(super) struct Portal {
    watched: watch::Sender<Watched>,
    commands: mpsc::Sender<Command>,
}

impl Portal {
    pub(super) fn start(
        app_id: &str,
        names: ShortcutNames,
        sink: Sink,
        held: watch::Sender<Held>,
    ) -> (Self, watch::Receiver<KeysStatus>) {
        let (commands, rx) = mpsc::channel(4);
        let (watched, wanted) = watch::channel(Watched::default());
        let (shown, status) = watch::channel(KeysStatus::default());
        let task = Worker {
            app_id: app_id.to_owned(),
            names,
            wanted,
            commands: rx,
            keys: Keys {
                watched: Watched::default(),
                talking: false,
                status: KeysStatus::default(),
                sink,
                shown,
                down: Held::default(),
                held,
            },
            bound: None,
            waiting: None,
        };
        // detached: ends when the handle drops `commands`; a panic closes that channel,
        // which the callers report.
        tokio::spawn(task.run());
        (Self { watched, commands }, status)
    }

    pub(super) fn watch(&self, keys: Watched) {
        self.watched.send_replace(keys);
    }

    pub(super) async fn bind(&self, keys: Watched) -> Result<(), BindError> {
        self.ask(|answer| Command::Bind(keys, answer)).await
    }

    pub(super) async fn configure(&self) -> Result<(), BindError> {
        self.ask(Command::Configure).await
    }

    async fn ask(&self, command: impl FnOnce(Answer) -> Command) -> Result<(), BindError> {
        let (answer, rx) = oneshot::channel();
        let _ = self.commands.send(command(answer)).await;
        rx.await.unwrap_or(Err(BindError::Failed))
    }
}

struct Worker {
    app_id: String,
    names: ShortcutNames,
    wanted: watch::Receiver<Watched>,
    commands: mpsc::Receiver<Command>,
    keys: Keys,
    /// What the user bound in this run: a portal that restarts gets it
    /// again (it shows no dialog for shortcuts it knows).
    bound: Option<Watched>,
    /// A bind asked for while there was no session.
    waiting: Option<(Watched, Answer)>,
}

/// Why a session ended.
enum End {
    /// The app no longer wants global keys.
    Stop,
    /// A session takes one bind only, and another one is due.
    Renew,
    /// The portal or the bus went away, or refused.
    Lost,
}

/// A bind in progress: its outcome is the bound list.
type Binding<'a> = BoxFuture<'a, Result<Vec<(String, String)>, BindError>>;

/// Why there is no session.
#[derive(Debug, thiserror::Error)]
enum Trouble {
    #[error("no answer")]
    NoAnswer,
    #[error(transparent)]
    Portal(#[from] ashpd::Error),
    #[error(transparent)]
    Bus(#[from] zbus::Error),
}

async fn in_time<T, E>(call: impl Future<Output = Result<T, E>>) -> Result<T, Trouble>
where
    Trouble: From<E>,
{
    match tokio::time::timeout(CALL_TIMEOUT, call).await {
        Ok(done) => Ok(done?),
        Err(_) => Err(Trouble::NoAnswer),
    }
}

impl Worker {
    async fn run(mut self) {
        let mut wait = RETRY_FIRST;
        loop {
            let started = tokio::time::Instant::now();
            match self.serve().await {
                Ok(End::Stop) => return,
                Ok(End::Renew) => {
                    wait = RETRY_FIRST;
                    continue;
                }
                Ok(End::Lost) => tracing::info!("global keys: the portal session ended"),
                Err(e) => tracing::info!(error = %e, "global keys: no portal session"),
            }
            if let Some((_, answer)) = self.waiting.take() {
                let _ = answer.send(Err(match self.keys.status.backend {
                    Backend::Portal => BindError::Failed,
                    Backend::Polling | Backend::None => BindError::Unsupported,
                }));
            }
            if started.elapsed() >= GOOD_SESSION {
                wait = RETRY_FIRST;
            }
            if !self.rest(wait).await {
                return;
            }
            wait = wait.saturating_mul(2).min(RETRY_LONGEST);
        }
    }

    /// Waits before the next try; a bind the user asks for ends the wait.
    /// `false` when global keys are no longer wanted.
    async fn rest(&mut self, wait: Duration) -> bool {
        let until = tokio::time::Instant::now() + wait;
        loop {
            // Cancel safety: a sleep until a fixed time, and two receivers.
            let command = tokio::select! {
                () = tokio::time::sleep_until(until) => return true,
                Ok(()) = self.wanted.changed() => {
                    self.keys.watch(*self.wanted.borrow_and_update());
                    continue;
                }
                command = self.commands.recv() => command,
            };
            match command {
                None => return false,
                Some(Command::Bind(keys, answer)) => {
                    self.waiting = Some((keys, answer));
                    return true;
                }
                Some(Command::Configure(answer)) => {
                    let _ = answer.send(Err(BindError::Unsupported));
                }
            }
        }
    }

    /// Holds one portal session until it ends.
    async fn serve(&mut self) -> Result<End, Trouble> {
        let end = self.session().await;
        // No key can arrive any more.
        let refused = self.keys.status.refused;
        self.keys.show(KeysStatus {
            backend: if refused || matches!(end, Ok(End::Renew)) {
                Backend::Portal
            } else {
                Backend::None
            },
            refused,
            ..KeysStatus::default()
        });
        end
    }

    async fn session(&mut self) -> Result<End, Trouble> {
        let bus = in_time(zbus::Connection::session()).await?;
        // An older portal has no registry and tells the app another way.
        if let Ok(id) = self.app_id.parse() {
            let call = ashpd::register_host_app_with_connection(bus.clone(), id);
            if let Err(e) = in_time(call).await {
                tracing::info!(error = %e, "global keys: the app id was not registered");
            }
        }
        self.keys.status.refused = false;
        let portal = in_time(GlobalShortcuts::with_connection(bus.clone())).await?;
        let session = match in_time(portal.create_session(Default::default())).await {
            Ok(session) => session,
            Err(e) => {
                self.keys.status.refused = matches!(&e, Trouble::Portal(ashpd::Error::Response(_)));
                return Err(e);
            }
        };
        let mut activated = in_time(portal.receive_activated()).await?.fuse();
        let mut deactivated = in_time(portal.receive_deactivated()).await?.fuse();
        let mut changed = in_time(portal.receive_shortcuts_changed()).await?.fuse();
        let mut closed = in_time(session.receive_closed()).await?.fuse();
        let dbus = in_time(zbus::fdo::DBusProxy::new(&bus)).await?;
        let mut owner = in_time(dbus.receive_name_owner_changed_with_args(&[(0, PORTAL)]))
            .await?
            .fuse();

        let version = portal.version();
        let listed = in_time(async {
            let request = portal.list_shortcuts(&session, Default::default()).await?;
            request.response()
        })
        .await;
        // Said with what is bound already, so nobody takes a portal that is
        // still answering for one that holds nothing.
        self.keys.status = KeysStatus {
            backend: Backend::Portal,
            can_configure: version >= 2,
            ..KeysStatus::default()
        };
        let listed = listed.map_or_else(
            |e| {
                tracing::info!(error = %e, "global keys: the shortcuts were not listed");
                Vec::new()
            },
            |list| pairs(list.shortcuts()),
        );
        self.keys.bound(&listed);

        let bind = |names: &ShortcutNames, keys: Watched| -> Binding<'_> {
            let wanted = shortcuts(names, keys);
            let (portal, session) = (&portal, &session);
            async move {
                let call = async {
                    portal
                        .bind_shortcuts(session, &wanted, None, Default::default())
                        .await?
                        .response()
                };
                match tokio::time::timeout(BIND_TIMEOUT, call).await {
                    Ok(Ok(list)) => Ok(pairs(list.shortcuts())),
                    Ok(Err(ashpd::Error::Response(ResponseError::Cancelled))) => {
                        Err(BindError::Cancelled)
                    }
                    Ok(Err(e)) => {
                        tracing::warn!(error = %e, "global keys: the shortcuts were not bound");
                        Err(BindError::Failed)
                    }
                    Err(_) => Err(BindError::Cancelled),
                }
            }
            .boxed()
        };
        // The bind in progress, what it asks for and who asked.
        let mut binding: Option<(Binding<'_>, Watched, Option<Answer>)> = match self.waiting.take()
        {
            Some((keys, answer)) => Some((bind(&self.names, keys), keys, Some(answer))),
            None => self.bound.map(|keys| (bind(&self.names, keys), keys, None)),
        };
        // The portal's rule: one bind for each session, whatever came of it.
        let mut tried = binding.is_some();
        let end = loop {
            // Cancel safety: every arm is a stream's `next`, a receiver
            // or the bind future, which is kept across rounds.
            tokio::select! {
                e = activated.next() => match e {
                    Some(e) => self.keys.activated(e.shortcut_id()),
                    None => break End::Lost,
                },
                e = deactivated.next() => match e {
                    Some(e) => self.keys.deactivated(e.shortcut_id()),
                    None => break End::Lost,
                },
                e = changed.next() => match e {
                    Some(e) => self.keys.bound(&pairs(e.shortcuts())),
                    None => break End::Lost,
                },
                _ = closed.next() => break End::Lost,
                _ = owner.next() => break End::Lost,
                done = async {
                    match binding.as_mut() {
                        Some((call, ..)) => call.await,
                        None => std::future::pending().await,
                    }
                } => {
                    let Some((_, keys, answer)) = binding.take() else {
                        continue;
                    };
                    let done = done.map(|list| {
                        self.keys.bound(&list);
                        self.bound = Some(keys);
                    });
                    let failed = done.is_err();
                    match answer {
                        Some(answer) => {
                            let _ = answer.send(done);
                            // The earlier shortcuts went with their session.
                            if failed && self.bound.is_some() {
                                break End::Renew;
                            }
                        }
                        // The user turned down what they did not ask for
                        // now: never again by itself.
                        None if done == Err(BindError::Cancelled) => self.bound = None,
                        None => {}
                    }
                }
                Ok(()) = self.wanted.changed() => {
                    self.keys.watch(*self.wanted.borrow_and_update());
                }
                command = self.commands.recv() => match command {
                    None => break End::Stop,
                    Some(Command::Bind(keys, answer)) if !tried => {
                        tried = true;
                        binding = Some((bind(&self.names, keys), keys, Some(answer)));
                    }
                    Some(Command::Bind(keys, answer)) if binding.is_none() => {
                        self.waiting = Some((keys, answer));
                        break End::Renew;
                    }
                    // One dialog is open already.
                    Some(Command::Bind(_, answer)) => {
                        let _ = answer.send(Err(BindError::Failed));
                    }
                    Some(Command::Configure(answer)) => {
                        let call = portal.configure_shortcuts(&session, None, Default::default());
                        let _ = answer.send(in_time(call).await.map_err(|e| {
                            tracing::warn!(error = %e, "global keys: no shortcut settings");
                            BindError::Failed
                        }));
                    }
                },
            }
        };
        if let Some((_, _, Some(answer))) = binding.take() {
            let _ = answer.send(Err(BindError::Failed));
        }
        if matches!(end, End::Stop | End::Renew) {
            let _ = in_time(session.close()).await;
        }
        Ok(end)
    }
}
