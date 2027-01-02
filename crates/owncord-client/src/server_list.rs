// Ported from J3vb/OwnCord (AGPL-3.0), Client/src/features/discovery/serverList.ts
// and Client/src/lib/net/listedCert.ts at 4d5402b30524e021e681806a4991361b542128a1.

//! The public server list: one file, read as a whole and filtered here, so no
//! listed server and no search text leaves the device. The list is other
//! people's text: every value is checked again, and a row that breaks a rule
//! is left out.

mod rows;
mod values;

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime};

use owncord_persist::MAX_PROFILE_FIELD_BYTES;
use owncord_transport::{ListedRow, ServerKey};

use crate::client::ClientHandle;
use crate::flow::{ServerHealth, needs_update};
pub use values::{Region, Tag};

/// Where the list lives for people: to read its rules, list a server or
/// report one.
pub const DIRECTORY_URL: &str = "https://github.com/J3vb/OwnCord-Directory";
/// The list itself.
pub(crate) const LIST_URL: &str =
    "https://raw.githubusercontent.com/J3vb/OwnCord-Directory/main/servers.json";
/// How long a copy is used before it is downloaded again.
const FRESH: Duration = Duration::from_hours(6);

/// A server whose owner asked to be in the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListedServer {
    /// Its address in small letters.
    pub host: String,
    /// The key a sign-in there or a saved server gets.
    pub key: ServerKey,
    /// Its name.
    pub name: String,
    /// What it is about.
    pub description: String,
    /// The tags this build knows.
    pub tags: Vec<Tag>,
    /// Two-letter language codes.
    pub languages: Vec<String>,
    /// Where it is, when the owner says so.
    pub region: Option<Region>,
    /// The owner approves each new account.
    pub needs_approval: bool,
    /// The SHA-256 of its certificate in small letters with colons.
    pub cert_sha256: Option<String>,
    /// The protocol it speaks.
    pub protocol_epoch: u32,
}

impl ListedServer {
    /// Which side is too old for the other, from what the list says.
    pub fn needs_update(&self) -> Option<ServerHealth> {
        needs_update(Some(self.protocol_epoch))
    }

    /// Its name as the saved servers can keep it.
    pub fn name_to_save(&self) -> &str {
        let end = self.name.floor_char_boundary(MAX_PROFILE_FIELD_BYTES);
        self.name.split_at(end).0
    }

    /// The page that reports it to the people who keep the list.
    pub fn report_url(&self) -> String {
        let page = format!("{DIRECTORY_URL}/issues/new");
        let what = [("template", "report.yml"), ("host", self.host.as_str())];
        url::Url::parse_with_params(&page, what).map_or(page, String::from)
    }
}

/// What the user looks for; an empty part lets every server through.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ListFilter {
    /// Looked for in the name and the description.
    pub text: String,
    /// Only servers with this tag.
    pub tag: Option<Tag>,
    /// Only servers with this language.
    pub language: Option<String>,
    /// Only servers there.
    pub region: Option<Region>,
}

impl ListFilter {
    /// Whether `server` passes every part.
    pub fn matches(&self, server: &ListedServer) -> bool {
        let text = self.text.trim().to_lowercase();
        (self.tag.is_none_or(|tag| server.tags.contains(&tag)))
            && (self.language.as_ref()).is_none_or(|l| server.languages.contains(l))
            && (self.region.is_none() || server.region == self.region)
            && (text.is_empty()
                || server.name.to_lowercase().contains(&text)
                || server.description.to_lowercase().contains(&text))
    }
}

#[derive(Default)]
struct Kept {
    copy: Option<(SystemTime, Arc<[ListedServer]>)>,
    /// What the list says of the certificates of the servers the user went on
    /// with; a later sign-in there may still ask about one.
    certs: HashMap<ServerKey, String>,
}

/// The list as this run of the app has it. Nothing of it is written to disk.
#[derive(Default)]
pub struct PublicServers {
    kept: Mutex<Kept>,
    /// Held while the list comes in, so it is downloaded once.
    loading: tokio::sync::Mutex<()>,
}

impl std::fmt::Debug for PublicServers {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PublicServers").finish_non_exhaustive()
    }
}

impl PublicServers {
    /// The servers that can be joined, downloaded when there is no fresh copy
    /// at `now`. An older copy does when that fails; `None` without one.
    pub async fn load(
        &self,
        client: &ClientHandle,
        now: SystemTime,
    ) -> Option<Arc<[ListedServer]>> {
        self.load_with(now, || client.public_list()).await
    }

    async fn load_with<F>(
        &self,
        now: SystemTime,
        download: impl FnOnce() -> F,
    ) -> Option<Arc<[ListedServer]>>
    where
        F: Future<Output = Option<Vec<ListedRow>>>,
    {
        let _one = self.loading.lock().await;
        if let Some(servers) = self.fresh(now) {
            return Some(servers);
        }
        let rows = download().await;
        let mut kept = self.kept();
        if let Some(rows) = rows {
            let servers = joinable(&rows);
            let listed: HashMap<&ServerKey, &String> = (servers.iter())
                .filter_map(|s| Some((&s.key, s.cert_sha256.as_ref()?)))
                .collect();
            kept.certs.retain(|key, cert| {
                let now = listed.get(key);
                if let Some(now) = now {
                    (*now).clone_into(cert);
                }
                now.is_some()
            });
            kept.copy = Some((now, servers));
        }
        kept.copy.as_ref().map(|(_, servers)| Arc::clone(servers))
    }

    fn fresh(&self, now: SystemTime) -> Option<Arc<[ListedServer]>> {
        let kept = self.kept();
        let (at, servers) = kept.copy.as_ref()?;
        // A clock that was set back gives no age, and a new copy.
        let age = now.duration_since(*at).ok()?;
        (age < FRESH).then(|| Arc::clone(servers))
    }

    /// The user goes on with `server`: its certificate is compared with what
    /// the list says once one is asked about.
    pub fn join(&self, server: &ListedServer) {
        let mut kept = self.kept();
        match &server.cert_sha256 {
            Some(cert) => kept.certs.insert(server.key.clone(), cert.clone()),
            None => kept.certs.remove(&server.key),
        };
    }

    /// Whether `fingerprint` is the one the list gives for `key`; `None` when
    /// it gives none. A hint beside the question, never an answer to it.
    pub fn cert_matches(&self, key: &ServerKey, fingerprint: &str) -> Option<bool> {
        let kept = self.kept();
        let listed = kept.certs.get(key)?;
        Some(listed.eq_ignore_ascii_case(fingerprint))
    }

    fn kept(&self) -> std::sync::MutexGuard<'_, Kept> {
        self.kept.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The good rows, the first of each server.
fn joinable(rows: &[ListedRow]) -> Arc<[ListedServer]> {
    let mut seen = HashSet::new();
    (rows.iter().filter_map(rows::read))
        .filter(|server| seen.insert(server.key.clone()))
        .collect()
}

#[cfg(test)]
mod tests;
