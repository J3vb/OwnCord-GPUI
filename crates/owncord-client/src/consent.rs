//! Consent for content from other sites (UI-21, D-210, EXT-1): each server's
//! choice, kept on its saved profile, and the items the user let load one by
//! one, kept for this run only. The media fetches refuse an address this
//! does not allow.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use owncord_text::embed_link::{youtube_id, youtube_oembed, youtube_still};

use crate::profiles::{ExternalChoice, ProfileStore};

/// The consent state. Without [`Consent::set_profiles`] choices last for
/// this run only.
#[derive(Default)]
pub struct Consent {
    profiles: OnceLock<Arc<ProfileStore>>,
    /// What this run knows per server key. Brought in line with the saved
    /// list on each use, so it follows a server forgotten or saved meanwhile.
    servers: Mutex<HashMap<String, Server>>,
}

#[derive(Default)]
struct Server {
    /// The saved entry this state belongs to; `None` while unsaved.
    incarnation: Option<u64>,
    /// The choice for a server not in the saved list.
    unsaved: Option<ExternalChoice>,
    /// Addresses admitted one by one.
    admitted: HashSet<String>,
}

impl std::fmt::Debug for Consent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Consent").finish_non_exhaustive()
    }
}

impl Consent {
    /// A consent state that keeps its choices on `profiles`.
    #[must_use]
    pub fn over(profiles: Arc<ProfileStore>) -> Arc<Self> {
        let consent = Arc::new(Self::default());
        consent.set_profiles(profiles);
        consent
    }

    /// Keeps each server's choice on its saved profile in `profiles`. Only
    /// the first call counts.
    pub fn set_profiles(&self, profiles: Arc<ProfileStore>) {
        let _ = self.profiles.set(profiles);
    }

    /// Runs `f` on the state of `key` after bringing it in line with the
    /// saved list: a server forgotten (and maybe saved again) starts over,
    /// and a server saved since moves its unsaved choice onto its profile.
    /// With `create` false a server this run knows nothing of is `None`.
    fn with<R>(&self, key: &str, create: bool, f: impl FnOnce(&mut Server) -> R) -> Option<R> {
        let profiles = self.profiles.get();
        let now = profiles.and_then(|p| p.incarnation(key));
        let mut servers = self.servers.lock().unwrap_or_else(PoisonError::into_inner);
        if create && !servers.contains_key(key) {
            servers.insert(
                key.to_owned(),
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
                if let (Some(choice), Some(p)) = (server.unsaved.take(), profiles)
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
    #[must_use]
    pub fn choice(&self, key: &str) -> Option<ExternalChoice> {
        let unsaved = self.with(key, false, |s| s.unsaved).flatten();
        (self.profiles.get())
            .and_then(|p| p.external_content(key))
            .or(unsaved)
    }

    /// Whether `url` may be fetched for the server `key`: its choice is to
    /// load automatically, or the user admitted the item this run.
    #[must_use]
    pub fn allowed(&self, key: &str, url: &str) -> bool {
        self.choice(key) == Some(ExternalChoice::Auto)
            || self
                .with(key, false, |s| s.admitted.contains(url))
                .unwrap_or(false)
    }

    /// Lets `url` on the server `key` load, for this run. A video link
    /// takes the still and the title its card fetches with it.
    pub fn admit(&self, key: &str, url: &str) {
        let video = youtube_id(url);
        self.with(key, true, |s| {
            s.admitted.insert(url.to_owned());
            if let Some(id) = video {
                s.admitted.insert(youtube_still(&id));
                s.admitted.insert(youtube_oembed(&id));
            }
        });
    }

    /// Sets the server `key`'s choice, on its profile when it has one.
    pub fn choose(&self, key: &str, choice: ExternalChoice) {
        let saved = (self.profiles.get())
            .is_some_and(|p| p.set_external_content(key, Some(choice)).is_ok());
        self.with(key, true, |s| {
            s.unsaved = (!saved).then_some(choice);
        });
    }

    /// Forgets every server's choice and every item let through, so each
    /// asks again.
    pub fn reset(&self) {
        (self.servers.lock())
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
        if let Some(p) = self.profiles.get() {
            let _ = p.reset_external_content();
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "tests")]
mod tests {
    use super::*;

    /// Forgetting a server drops what this run let load on it and its
    /// unsaved choice; a choice made while it was unsaved moves onto its
    /// profile once it is saved.
    #[test]
    fn state_follows_a_server_forgotten_or_saved() {
        let profiles = Arc::new(ProfileStore::new(None));
        let consent = Consent::default();
        consent.set_profiles(Arc::clone(&profiles));
        let url = "https://i.example.net/a.png";

        consent.choose("s", ExternalChoice::Auto);
        assert_eq!(profiles.external_content("s"), None, "not saved yet");
        assert!(consent.allowed("s", url));
        profiles.remember("s", "s", "me", None, 0).unwrap();
        assert_eq!(consent.choice("s"), Some(ExternalChoice::Auto));
        assert_eq!(
            profiles.external_content("s"),
            Some(ExternalChoice::Auto),
            "moved onto the profile"
        );

        profiles
            .set_external_content("s", Some(ExternalChoice::Ask))
            .unwrap();
        assert!(!consent.allowed("s", url));
        consent.admit("s", url);
        assert!(consent.allowed("s", url));
        assert!(!consent.allowed("t", url), "one server's item");
        profiles.forget("s");
        profiles.remember("s", "s", "me", None, 1).unwrap();
        assert!(!consent.allowed("s", url), "forgotten and saved again");
        assert_eq!(consent.choice("s"), None);
    }

    /// Admitting a video link admits what its card fetches, and a reset
    /// takes everything back.
    #[test]
    fn a_video_brings_its_still_and_title_and_a_reset_takes_all_back() {
        let consent = Consent::default();
        let link = "https://youtu.be/abc123";
        let card = [youtube_still("abc123"), youtube_oembed("abc123")];
        assert!(card.iter().all(|u| !consent.allowed("s", u)));
        consent.admit("s", link);
        assert!(card.iter().all(|u| consent.allowed("s", u)));
        consent.choose("s", ExternalChoice::Auto);
        consent.reset();
        assert!(!consent.allowed("s", link));
        assert_eq!(consent.choice("s"), None);
    }
}
