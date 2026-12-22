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

use std::sync::Arc;
use std::time::Duration;

use ashpd::desktop::ResponseError;
use ashpd::desktop::global_shortcuts::{GlobalShortcuts, NewShortcut, Shortcut};
use futures_util::StreamExt as _;
use futures_util::future::{BoxFuture, FutureExt as _};
use tokio::sync::{mpsc, oneshot, watch};

use super::{
    Backend, BindError, Held, KeyCode, KeyEvent, KeysStatus, ShortcutNames, Sink, Triggers,
    Watched, say_held,
};

const PORTAL: &str = "org.freedesktop.portal.Desktop";
const PUSH_TO_TALK: &str = "push-to-talk";
const MUTE: &str = "toggle-mute";
const DEAFEN: &str = "toggle-deafen";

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

/// What the portal's events mean.
struct Keys {
    watched: Watched,
    talking: bool,
    status: KeysStatus,
    sink: Sink,
    shown: watch::Sender<KeysStatus>,
    /// The keys that are down, as the portal says it.
    down: Held,
    held: watch::Sender<Held>,
}

impl Keys {
    fn talk(&mut self, down: bool) {
        if std::mem::replace(&mut self.talking, down) != down {
            (self.sink)(KeyEvent::PushToTalk(down));
        }
        self.down.push_to_talk = down;
        say_held(&self.held, self.down);
    }

    fn show(&mut self, status: KeysStatus) {
        self.status = status;
        if !self.status.push_to_talk_works() {
            self.talk(false);
        }
        // No key is bound: the release of one that is down cannot come.
        if self.status.triggers == Triggers::default() && !self.status.unnamed {
            self.down = Held::default();
            say_held(&self.held, self.down);
        }
        self.shown.send_if_modified(|s| {
            let changed = *s != self.status;
            if changed {
                s.clone_from(&self.status);
            }
            changed
        });
    }

    fn watch(&mut self, keys: Watched) {
        self.watched = keys;
        if keys.push_to_talk.is_none() {
            self.talk(false);
        }
        self.down = self.down.of(keys);
        say_held(&self.held, self.down);
    }

    fn activated(&mut self, id: &str) {
        match id {
            PUSH_TO_TALK if self.watched.push_to_talk.is_some() => self.talk(true),
            MUTE if self.watched.mute.is_some() => {
                (self.sink)(KeyEvent::Mute);
                self.down.mute = true;
            }
            DEAFEN if self.watched.deafen.is_some() => {
                (self.sink)(KeyEvent::Deafen);
                self.down.deafen = true;
            }
            _ => {}
        }
        say_held(&self.held, self.down);
    }

    fn deactivated(&mut self, id: &str) {
        match id {
            PUSH_TO_TALK => self.talk(false),
            MUTE => self.down.mute = false,
            DEAFEN => self.down.deafen = false,
            _ => {}
        }
        say_held(&self.held, self.down);
    }

    /// The portal holds these shortcuts: `(id, key as the desktop names
    /// it)`, with an empty name for an unbound one.
    fn bound(&mut self, list: &[(String, String)]) {
        let named = |id: &str| {
            list.iter()
                .find(|(i, key)| i == id && !key.is_empty())
                .map(|(_, key)| Arc::from(key.as_str()))
        };
        let triggers = Triggers {
            push_to_talk: named(PUSH_TO_TALK),
            mute: named(MUTE),
            deafen: named(DEAFEN),
        };
        let unnamed = triggers == Triggers::default()
            && [PUSH_TO_TALK, MUTE, DEAFEN]
                .iter()
                .all(|id| list.iter().any(|(i, _)| i == id));
        self.show(KeysStatus {
            triggers,
            unnamed,
            ..self.status.clone()
        });
    }
}

impl Drop for Keys {
    /// However the task ends, no key stays down and no backend is claimed.
    fn drop(&mut self) {
        self.show(KeysStatus::default());
    }
}

fn pairs(list: &[Shortcut]) -> Vec<(String, String)> {
    list.iter()
        .map(|s| (s.id().to_owned(), s.trigger_description().to_owned()))
        .collect()
}

/// The key to suggest for push-to-talk.
fn suggest_push_to_talk(key: Option<KeyCode>) -> Option<String> {
    key.filter(|k| k.portal_push_to_talk()).map(KeyCode::name)
}

/// The key to suggest for a shortcut: Ctrl+Shift with a letter or digit.
fn suggest_shortcut(key: Option<KeyCode>) -> Option<String> {
    // Letters and digits are their capital's ASCII code; F1 is a `p`.
    let c = char::from(key?.0);
    (c.is_ascii_uppercase() || c.is_ascii_digit())
        .then(|| format!("CTRL+SHIFT+{}", c.to_ascii_lowercase()))
}

fn shortcuts(names: &ShortcutNames, keys: Watched) -> [NewShortcut; 3] {
    [
        NewShortcut::new(PUSH_TO_TALK, &names.push_to_talk)
            .preferred_trigger(suggest_push_to_talk(keys.push_to_talk).as_deref()),
        NewShortcut::new(MUTE, &names.mute)
            .preferred_trigger(suggest_shortcut(keys.mute).as_deref()),
        NewShortcut::new(DEAFEN, &names.deafen)
            .preferred_trigger(suggest_shortcut(keys.deafen).as_deref()),
    ]
}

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

impl Held {
    /// `self` where `keys` still watches it.
    fn of(self, keys: Watched) -> Self {
        Self {
            push_to_talk: self.push_to_talk && keys.push_to_talk.is_some(),
            mute: self.mute && keys.mute.is_some(),
            deafen: self.deafen && keys.deafen.is_some(),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    fn keys() -> (Keys, Arc<Mutex<Vec<KeyEvent>>>) {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let s = Arc::clone(&seen);
        let key = |vk: u8| Some(KeyCode(vk));
        let keys = Keys {
            watched: Watched {
                push_to_talk: key(0x78),
                mute: key(b'M'),
                deafen: key(b'D'),
            },
            talking: false,
            status: KeysStatus {
                backend: Backend::Portal,
                ..KeysStatus::default()
            },
            sink: Arc::new(move |e| s.lock().unwrap().push(e)),
            shown: watch::channel(KeysStatus::default()).0,
            down: Held::default(),
            held: watch::channel(Held::default()).0,
        };
        (keys, seen)
    }

    fn list(ptt: &str, mute: &str, deafen: &str) -> Vec<(String, String)> {
        [(PUSH_TO_TALK, ptt), (MUTE, mute), (DEAFEN, deafen)]
            .map(|(i, k)| (i.to_owned(), k.to_owned()))
            .to_vec()
    }

    #[test]
    fn events_count_only_while_their_key_is_watched() {
        let (mut k, seen) = keys();
        k.bound(&list("F9", "Ctrl+Shift+M", "Ctrl+Shift+D"));
        k.activated(PUSH_TO_TALK);
        k.activated(PUSH_TO_TALK);
        k.activated(MUTE);
        k.deactivated(PUSH_TO_TALK);
        k.watch(Watched::default());
        k.activated(PUSH_TO_TALK);
        k.activated(DEAFEN);
        k.activated("something-else");
        assert_eq!(
            *seen.lock().unwrap(),
            [
                KeyEvent::PushToTalk(true),
                KeyEvent::Mute,
                KeyEvent::PushToTalk(false)
            ]
        );
    }

    /// Edge case: the desktop's settings unbind the key while it is down,
    /// or the task ends. Nothing would report the release any more.
    #[test]
    fn a_key_that_is_down_goes_up_when_its_shortcut_goes_away() {
        for unbind in [true, false] {
            let (mut k, seen) = keys();
            k.bound(&list("F9", "", ""));
            k.activated(PUSH_TO_TALK);
            if unbind {
                k.bound(&list("", "Ctrl+Shift+M", ""));
            }
            drop(k);
            assert_eq!(
                *seen.lock().unwrap(),
                [KeyEvent::PushToTalk(true), KeyEvent::PushToTalk(false)]
            );
        }
    }

    #[test]
    fn a_portal_that_names_no_key_still_counts_for_push_to_talk() {
        let (mut k, _) = keys();
        k.bound(&list("", "", ""));
        assert!(k.status.unnamed && k.status.push_to_talk_works());
        k.bound(&list("", "", "")[..1]);
        assert!(!k.status.unnamed, "not all three are there");
    }

    #[test]
    fn the_light_follows_the_keys_that_are_down() {
        let (mut k, _) = keys();
        k.bound(&list("F9", "Ctrl+Shift+M", ""));
        let held = k.held.subscribe();
        k.activated(PUSH_TO_TALK);
        k.activated(MUTE);
        let both = Held {
            push_to_talk: true,
            mute: true,
            deafen: false,
        };
        assert_eq!(*held.borrow(), both);
        k.deactivated(MUTE);
        assert!(!held.borrow().mute && held.borrow().push_to_talk);
        k.activated(MUTE);
        // Not watched any more: its release may not come.
        k.watch(Watched::default());
        assert_eq!(*held.borrow(), Held::default());
        k.watch(Watched {
            mute: Some(KeyCode(b'M')),
            ..Watched::default()
        });
        k.activated(MUTE);
        assert!(held.borrow().mute);
        drop(k);
        assert_eq!(*held.borrow(), Held::default());
    }

    #[test]
    fn only_keys_nobody_else_needs_are_suggested() {
        let key = |vk: u8| Some(KeyCode(vk));
        assert_eq!(suggest_push_to_talk(key(0x78)).as_deref(), Some("F9"));
        assert_eq!(suggest_push_to_talk(key(0x20)), None);
        assert_eq!(suggest_shortcut(key(b'M')).as_deref(), Some("CTRL+SHIFT+m"));
        assert_eq!(suggest_shortcut(key(0x70)), None);
    }
}
