//! The log line of a request that failed: which route, what came of it and
//! how long it took (LOG-1, LOG-2).

use reqwest::Method;
use tokio::time::Instant;
use url::Url;

use crate::error::TransportError;

/// The words of the server's routes. Any other part of a path is an id, a
/// code or a name, and is not logged.
const WORDS: &[&str] = &[
    "accept",
    "account",
    "ack",
    "act",
    "api",
    "api-tokens",
    "appeals",
    "around",
    "assign",
    "auth",
    "avatar",
    "banner",
    "block",
    "blocks",
    "categories",
    "channels",
    "close",
    "confirm",
    "decide",
    "delete",
    "dm-requests",
    "dms",
    "emoji",
    "enable",
    "favorites",
    "files",
    "forum",
    "gif",
    "group",
    "health",
    "icon",
    "id",
    "ignore",
    "image",
    "images",
    "invites",
    "link-previews",
    "lockdown",
    "login",
    "logout",
    "me",
    "media",
    "members",
    "messages",
    "mine",
    "moderation",
    "months",
    "notes",
    "notices",
    "nsfw-acknowledgement",
    "order",
    "owner",
    "password",
    "pins",
    "privacy",
    "purge",
    "queue",
    "reactions",
    "recover",
    "recovery-codes",
    "recovery-kit",
    "register",
    "reports",
    "roles",
    "room",
    "search",
    "server",
    "server-icon",
    "server-info",
    "sessions",
    "stickers",
    "storage",
    "threads",
    "thumb",
    "timeout",
    "totp",
    "trending",
    "untimeout",
    "uploads",
    "users",
    "v1",
    "verify-totp",
    "warn",
    "withdraw",
];

/// `path` with `{id}` for every part that is not one of [`WORDS`].
fn route(path: &str) -> String {
    let named = |part: &str| part.is_empty() || WORDS.contains(&part);
    let shown = |part| if named(part) { part } else { "{id}" };
    path.split('/').map(shown).collect::<Vec<_>>().join("/")
}

/// A request under way.
pub(super) struct Asked {
    method: Method,
    route: String,
    since: Instant,
}

impl Asked {
    /// A `method` request of `url`, sent now.
    pub(super) fn now(method: &Method, url: &Url) -> Self {
        Self {
            method: method.clone(),
            route: route(url.path()),
            since: Instant::now(),
        }
    }

    /// It failed. A refusal is an everyday answer; anything else is not.
    pub(super) fn failed(&self, error: &TransportError) {
        let Self { method, route, .. } = self;
        let ms = u64::try_from(self.since.elapsed().as_millis()).unwrap_or(u64::MAX);
        match error {
            TransportError::Http { status, api_code } if *status < 500 => {
                tracing::debug!(%method, route, status, ?api_code, ms, "the server refused a request");
            }
            e => tracing::warn!(%method, route, error = %e, ms, "a request failed"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::route;

    #[test]
    fn a_route_is_named_without_what_it_is_about() {
        for (path, named) in [
            ("/api/v1/auth/me", "/api/v1/auth/me"),
            ("/api/v1/dms/41", "/api/v1/dms/{id}"),
            ("/api/v1/invites/xyzzy", "/api/v1/invites/{id}"),
            (
                "/api/v1/channels/3/messages/9/reactions/%F0%9F%91%8D/users",
                "/api/v1/channels/{id}/messages/{id}/reactions/{id}/users",
            ),
        ] {
            assert_eq!(route(path), named);
        }
    }
}
