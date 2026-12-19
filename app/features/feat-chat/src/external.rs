//! Consent for content from other sites (UI-21, D-210): each server's
//! choice, kept on its saved profile, and the items the user let load one
//! by one, kept for this run only.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use gpui::{App, Global};
use owncord_client::{ExternalChoice, ProfileStore};
use owncord_viewmodel::embeds::concealed;

/// The consent state. Without [`init_external_content`] choices last for
/// this run only.
#[derive(Default)]
pub struct ExternalContent {
    profiles: Option<Arc<ProfileStore>>,
    /// What this run knows per server key. Brought in line with the saved
    /// list on each use, so it follows a server forgotten or saved meanwhile.
    servers: RefCell<HashMap<Arc<str>, Server>>,
}

#[derive(Default)]
struct Server {
    /// The saved entry this state belongs to; `None` while unsaved.
    incarnation: Option<u64>,
    /// The choice for a server not in the saved list.
    unsaved: Option<ExternalChoice>,
    /// Items admitted one by one.
    admitted: HashSet<Arc<str>>,
}

impl Global for ExternalContent {}

/// Keeps each server's choice on its saved profile in `profiles`.
pub fn init_external_content(profiles: Arc<ProfileStore>, cx: &mut App) {
    cx.set_global(ExternalContent {
        profiles: Some(profiles),
        ..ExternalContent::default()
    });
}

impl ExternalContent {
    fn saved(&self, key: &str) -> Option<u64> {
        self.profiles.as_ref().and_then(|p| p.incarnation(key))
    }

    /// Runs `f` on the state of `key` after bringing it in line with the
    /// saved list: a server forgotten (and maybe saved again) starts over,
    /// and a server saved since moves its unsaved choice onto its profile.
    /// With `create` false a server this run knows nothing of is `None`.
    fn with<R>(&self, key: &str, create: bool, f: impl FnOnce(&mut Server) -> R) -> Option<R> {
        let now = self.saved(key);
        let mut servers = self.servers.borrow_mut();
        if create && !servers.contains_key(key) {
            servers.insert(
                Arc::from(key),
                Server {
                    incarnation: now,
                    ..Server::default()
                },
            );
        }
        let server = servers.get_mut(key)?;
        match (server.incarnation, now) {
            (Some(was), _) if Some(was) != now => {
                *server = Server {
                    incarnation: now,
                    ..Server::default()
                };
            }
            (None, Some(_)) => {
                if let (Some(choice), Some(p)) = (server.unsaved.take(), &self.profiles)
                    && p.external_content(key).is_none()
                {
                    let _ = p.set_external_content(key, Some(choice));
                }
                server.incarnation = now;
            }
            _ => {}
        }
        Some(f(server))
    }

    /// The choice of the server `key`; `None` until the user picks one.
    pub fn choice(key: &str, cx: &App) -> Option<ExternalChoice> {
        let this = cx.try_global::<Self>()?;
        let unsaved = this.with(key, false, |s| s.unsaved).flatten();
        this.profiles
            .as_ref()
            .and_then(|p| p.external_content(key))
            .or(unsaved)
    }

    /// Whether `url` on the server `key` shows only its Load button.
    pub fn concealed(key: &str, url: &str, cx: &App) -> bool {
        let choice = Self::choice(key, cx);
        let admitted = cx
            .try_global::<Self>()
            .and_then(|c| c.with(key, false, |s| s.admitted.contains(url)))
            .unwrap_or(false);
        if admitted {
            return false;
        }
        concealed(choice, &HashSet::new(), url)
    }

    /// Lets `url` on the server `key` load, for this run.
    pub fn admit(key: &Arc<str>, url: &Arc<str>, cx: &mut App) {
        cx.default_global::<Self>().with(key, true, |s| {
            s.admitted.insert(Arc::clone(url));
        });
    }

    /// Sets the server `key`'s choice, on its profile when it has one.
    pub fn choose(key: &Arc<str>, choice: ExternalChoice, cx: &mut App) {
        let this = cx.default_global::<Self>();
        let saved = this
            .profiles
            .as_ref()
            .is_some_and(|p| p.set_external_content(key, Some(choice)).is_ok());
        this.with(key, true, |s| {
            s.unsaved = (!saved).then_some(choice);
        });
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "tests")]
mod tests {
    use super::*;

    /// Forgetting a server drops what this run let load on it and its
    /// unsaved choice; a choice made while it was unsaved moves onto its
    /// profile once it is saved.
    #[gpui::test]
    fn state_follows_a_server_forgotten_or_saved(cx: &mut gpui::TestAppContext) {
        let profiles = Arc::new(ProfileStore::new(None));
        let p = Arc::clone(&profiles);
        cx.update(|cx| init_external_content(p, cx));
        let key: Arc<str> = Arc::from("s");
        let url: Arc<str> = Arc::from("https://i.example.net/a.png");

        cx.update(|cx| ExternalContent::choose(&key, ExternalChoice::Auto, cx));
        assert_eq!(profiles.external_content("s"), None, "not saved yet");
        assert!(!cx.update(|cx| ExternalContent::concealed(&key, &url, cx)));
        profiles.remember("s", "s", "me", None, 0).unwrap();
        assert_eq!(
            cx.update(|cx| ExternalContent::choice(&key, cx)),
            Some(ExternalChoice::Auto)
        );
        assert_eq!(
            profiles.external_content("s"),
            Some(ExternalChoice::Auto),
            "moved onto the profile"
        );

        profiles
            .set_external_content("s", Some(ExternalChoice::Ask))
            .unwrap();
        cx.update(|cx| ExternalContent::admit(&key, &url, cx));
        assert!(!cx.update(|cx| ExternalContent::concealed(&key, &url, cx)));
        profiles.forget("s");
        profiles.remember("s", "s", "me", None, 1).unwrap();
        assert!(
            cx.update(|cx| ExternalContent::concealed(&key, &url, cx)),
            "a server saved again starts over"
        );
        assert_eq!(cx.update(|cx| ExternalContent::choice(&key, cx)), None);
    }
}
