//! Signing in at launch (UI-151): every saved server with Auto connect,
//! each on its own and apart from the sign-in screen, so a slow or missing
//! server holds up nobody. The first in line that is there takes the place
//! of the sign-in screen; the others wait in their tabs. An app that started
//! in the tray (D-361) signs in the same way: none of it needs a window.

use std::cell::RefCell;
use std::hash::{BuildHasher as _, Hasher as _};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui::{App, AsyncApp, Entity};
use owncord_client::SavedServer;
use owncord_client::types::{FailureKind, Unreached};
use owncord_ui::{Key, Text, Toast, ToastKind, dismiss_toast, streamer};
use owncord_viewmodel::{ComeBack, OnConnect, ViewModels};

use crate::backend::{BackendStep, ConnectBackend, SignedInfo, StepFailure};
use crate::view::{Place, put_in_tab};

mod kept;

/// The waits between tries while a server cannot take the sign-in; the last
/// one repeats. At login the network is often still coming up.
const RETRY: [Duration; 4] = [
    Duration::from_secs(5),
    Duration::from_secs(15),
    Duration::from_secs(30),
    Duration::from_secs(60),
];

/// Up to this many milliseconds more, so a server that comes back is not
/// asked by everyone at once.
const JITTER_MS: u64 = 3_000;

/// How a server of the launch stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Standing {
    /// Under way.
    Waiting,
    /// Signed in, in its tab.
    Here(Place),
    /// Not there now: it is tried again later, or the user took over.
    Away,
    /// Only the user can go on: a code, a password, a certificate.
    NeedsUser,
}

/// What a launch does next.
#[derive(Debug, Default, PartialEq, Eq)]
struct Next {
    /// The place that takes over from the sign-in screen.
    show: Option<Place>,
    /// The server the sign-in screen goes on with.
    ask: Option<Arc<str>>,
    /// The servers the user hears about.
    tell: Vec<Arc<str>>,
}

/// The servers of a launch, the one shown last first.
#[derive(Debug)]
struct Line {
    servers: Vec<(Arc<str>, Standing)>,
    decided: bool,
}

impl Line {
    fn new(keys: &[Arc<str>], last_shown: Option<&str>) -> Self {
        let mut servers: Vec<_> = (keys.iter())
            .map(|k| (Arc::clone(k), Standing::Waiting))
            .collect();
        servers.sort_by_key(|(k, _)| Some(&**k) != last_shown);
        Self {
            servers,
            decided: false,
        }
    }

    /// The server `key` stands at `now`. What the app shows is decided once,
    /// as soon as no server further ahead in line can still come.
    fn settle(&mut self, key: &str, now: Standing) -> Next {
        if let Some(entry) = self.servers.iter_mut().find(|(k, _)| &**k == key) {
            entry.1 = now;
        }
        let mut next = Next::default();
        if self.decided {
            if now == Standing::NeedsUser {
                next.tell.push(key.into());
            }
            return next;
        }
        let standing = |s: fn(&Standing) -> bool| self.servers.iter().find(move |(_, x)| s(x));
        match standing(|s| matches!(s, Standing::Waiting | Standing::Here(_))) {
            Some((_, Standing::Here(place))) => next.show = Some(*place),
            Some(_) => return next,
            None => {
                next.ask = standing(|s| *s == Standing::NeedsUser).map(|(k, _)| Arc::clone(k));
                if next.ask.is_none() {
                    return next;
                }
            }
        }
        self.decided = true;
        next.tell = (self.servers.iter())
            .filter(|(k, s)| *s == Standing::NeedsUser && next.ask.as_ref() != Some(k))
            .map(|(k, _)| Arc::clone(k))
            .collect();
        next
    }
}

/// Signs in to the servers of the launch, once per app run.
pub(crate) fn start(backend: &Rc<dyn ConnectBackend>, models: &Entity<ViewModels>, cx: &mut App) {
    let keys: Vec<Arc<str>> = (backend.launch_servers().into_iter())
        .map(Arc::from)
        .collect();
    if keys.is_empty() {
        return;
    }
    let m = models.read(cx);
    let last_shown = m.layout.read(cx).shown_server();
    let line = Rc::new(RefCell::new(Line::new(&keys, last_shown)));
    let keys: Rc<[Arc<str>]> = keys.into();
    for key in keys.iter() {
        let launch = Launch {
            key: Arc::clone(key),
            all: Rc::clone(&keys),
            line: Rc::clone(&line),
            backend: Rc::clone(backend),
            models: models.clone(),
        };
        cx.spawn(async move |cx| launch.run(cx).await).detach();
    }
}

/// The sign-in of one server of the launch.
#[derive(Clone)]
struct Launch {
    key: Arc<str>,
    all: Rc<[Arc<str>]>,
    line: Rc<RefCell<Line>>,
    backend: Rc<dyn ConnectBackend>,
    models: Entity<ViewModels>,
}

impl Launch {
    async fn run(self, cx: &mut AsyncApp) {
        let mut waits = RETRY.iter().chain(std::iter::repeat(&RETRY[3]));
        loop {
            let step = cx.update(|cx| {
                self.under_way(true, cx);
                self.backend.launch(&self.key, cx)
            });
            let (now, again) = match step.await {
                Some(Ok(BackendStep::Connected(info))) => {
                    (cx.update(|cx| Standing::Here(self.opened(info, cx))), None)
                }
                // The user signs in there by hand, or does not want it.
                None => (Standing::Away, None),
                Some(result) => match try_again(&result) {
                    Some(least) => (Standing::Away, Some(least)),
                    None => (Standing::NeedsUser, None),
                },
            };
            cx.update(|cx| {
                self.under_way(false, cx);
                self.settle(now, cx);
            });
            let Some(least) = again else {
                return;
            };
            let jitter = std::hash::RandomState::new().build_hasher().finish() % JITTER_MS;
            let wait = waits.next().copied().unwrap_or(least).max(least);
            let wait = wait + Duration::from_millis(jitter);
            cx.background_executor().timer(wait).await;
            if cx.update(|cx| self.is_open(cx)) {
                return;
            }
        }
    }

    fn is_open(&self, cx: &App) -> bool {
        self.models.read(cx).session_of(&self.key, cx).is_some()
    }

    fn under_way(&self, on: bool, cx: &mut App) {
        let servers = self.models.read(cx).servers.clone();
        servers.update(cx, |s, cx| {
            s.set_launching(&self.key, on);
            cx.notify();
        });
    }

    fn opened(&self, info: SignedInfo, cx: &mut App) -> Place {
        let kept = info.waiting.then_some(info.session);
        let place = self.in_tab(info, cx);
        if let Some(session) = kept {
            self.clone().follow(session, cx);
        }
        place
    }

    fn in_tab(&self, info: SignedInfo, cx: &mut App) -> Place {
        let saved = self.backend.saved_servers();
        put_in_tab(info, &self.models, &saved, Some(&self.all), cx)
    }

    fn settle(&self, now: Standing, cx: &mut App) {
        let next = self.line.borrow_mut().settle(&self.key, now);
        let navigator = self.models.read(cx).navigator.clone();
        // What the user is doing on the sign-in screen goes first.
        let idle = navigator.read(cx).is_connect_idle();
        let mut tell = next.tell;
        let saved = self.backend.saved_servers();
        if let Some(place) = next.show.filter(|_| idle) {
            place.open(&self.models, cx);
        }
        if let Some(server) = next.ask {
            if idle {
                go_to_sign_in(come_back_to(server, &saved), &self.models, cx);
            } else {
                tell.insert(0, server);
            }
        }
        for key in tell {
            self.tell(key, &saved, cx);
        }
    }

    /// Says that the server `key` waits for the user, with the way there. It
    /// stays until it is closed or the user is signed in there.
    fn tell(&self, key: Arc<str>, saved: &[SavedServer], cx: &mut App) {
        let to = come_back_to(Arc::clone(&key), saved);
        let go = move |m: &_, cx: &mut App| go_to_sign_in(to.clone(), m, cx);
        self.say(&key, saved, go, cx);
    }

    /// The message that the server `key` waits for the user; its button does
    /// `go`.
    fn say(
        &self,
        key: &str,
        saved: &[SavedServer],
        go: impl Fn(&Entity<ViewModels>, &mut App) + 'static,
        cx: &mut App,
    ) {
        let name = (saved.iter())
            .find(|s| *s.key == *key)
            .map_or(key, SavedServer::shown_name);
        let name = streamer::server_text(key, name, cx);
        let models = self.models.downgrade();
        let words = Text::new(Key::LaunchNeedsUser).arg("server", name);
        let toast = Toast::new(ToastKind::Warning, words)
            .action(Text::new(Key::SignInTitle), move |_, cx| {
                if let Some(models) = models.upgrade() {
                    go(&models, cx);
                }
            })
            .sticky()
            .show(cx);
        let servers = self.models.read(cx).servers.clone();
        let key = key.to_owned();
        cx.observe(&servers, move |servers, cx| {
            let entries = servers.read(cx).entries();
            if entries
                .iter()
                .any(|e| *e.key == *key && e.session.is_some())
            {
                dismiss_toast(toast, cx);
            }
        })
        .detach();
    }
}

fn go_to_sign_in(to: OnConnect, models: &Entity<ViewModels>, cx: &mut App) {
    let navigator = models.read(cx).navigator.clone();
    navigator.update(cx, |n, cx| {
        n.go_to_connect(to);
        cx.notify();
    });
}

/// The sign-in to the server `key` on the sign-in screen, as the account
/// remembered there.
fn come_back_to(server: Arc<str>, saved: &[SavedServer]) -> OnConnect {
    let entry = saved.iter().find(|s| *s.key == *server);
    let user = entry.and_then(|s| s.remembered);
    OnConnect::SignIn(ComeBack { server, user })
}

/// The least to wait before the same request makes sense again; `None` when
/// only the user can help.
fn try_again(result: &Result<BackendStep, StepFailure>) -> Option<Duration> {
    let kind = match result {
        Ok(BackendStep::Busy(wait)) => return Some(wait.unwrap_or_default()),
        Ok(BackendStep::SigningOut) => return Some(Duration::ZERO),
        Ok(BackendStep::NotConnected(kind)) => *kind,
        Ok(_) => return None,
        Err(failure) => failure.kind,
    };
    match kind {
        // A filter that blocks is not made better by asking often.
        FailureKind::Unreachable(Unreached::Filtered) | FailureKind::RateLimited => {
            Some(Duration::from_secs(60))
        }
        // The keychain opens with the user's desktop.
        FailureKind::Unreachable(_)
        | FailureKind::Server
        | FailureKind::Unavailable
        | FailureKind::NotOwnCord
        | FailureKind::Unreadable
        | FailureKind::Busy
        | FailureKind::SignOutPending
        | FailureKind::Session
        | FailureKind::Keychain => Some(Duration::ZERO),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use owncord_client::types::SessionId;

    use super::*;

    fn place(id: u64) -> Place {
        Place {
            session: SessionId::new(id).unwrap(),
            channel: None,
        }
    }

    fn line(last_shown: Option<&str>) -> Line {
        Line::new(&["a", "b", "c"].map(Arc::from), last_shown)
    }

    #[test]
    fn the_server_shown_last_is_waited_for_then_the_next_in_line() {
        let mut l = line(Some("b"));
        assert_eq!(l.settle("a", Standing::Here(place(1))), Next::default());
        let next = l.settle("b", Standing::Here(place(2)));
        assert_eq!(next.show, Some(place(2)));
        assert_eq!(l.settle("c", Standing::Here(place(3))), Next::default());

        let mut l = line(Some("b"));
        l.settle("a", Standing::Here(place(1)));
        assert_eq!(l.settle("b", Standing::Away).show, Some(place(1)));
        assert_eq!(l.settle("b", Standing::Here(place(2))).show, None);
    }

    #[test]
    fn a_server_that_needs_the_user_is_asked_about_only_without_another() {
        let mut l = line(None);
        assert_eq!(l.settle("a", Standing::NeedsUser), Next::default());
        assert_eq!(l.settle("b", Standing::NeedsUser), Next::default());
        let next = l.settle("c", Standing::Away);
        assert_eq!((next.show, next.ask), (None, Some("a".into())));
        assert_eq!(next.tell, ["b".into()]);

        let mut l = line(None);
        l.settle("a", Standing::NeedsUser);
        let next = l.settle("b", Standing::Here(place(2)));
        assert_eq!((next.show, next.ask), (Some(place(2)), None));
        assert_eq!(next.tell, ["a".into()]);
        assert_eq!(l.settle("c", Standing::NeedsUser).tell, ["c".into()]);
    }

    /// With every server away nothing is decided: the first that comes back
    /// is shown.
    #[test]
    fn the_first_server_back_is_shown_when_all_were_away() {
        let mut l = line(None);
        for key in ["a", "b", "c"] {
            assert_eq!(l.settle(key, Standing::Away), Next::default());
        }
        l.settle("c", Standing::Waiting);
        let next = l.settle("c", Standing::Here(place(3)));
        assert_eq!(next.show, Some(place(3)));
    }
}
