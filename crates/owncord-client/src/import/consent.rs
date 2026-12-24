//! The choice for content from other sites the user had made per server.

use serde_json::Value;

use super::server_key;
use crate::profiles::{ExternalChoice, SavedServer};

/// Puts the choices in `saved`, a JSON object by host, on `servers`. A server
/// without one asks, as there.
pub(super) fn put_on(servers: &mut [SavedServer], saved: Option<&Value>) {
    for (host, choice) in saved.and_then(Value::as_object).into_iter().flatten() {
        let choice = match choice.as_str() {
            Some("auto") => ExternalChoice::Auto,
            Some("ask") => ExternalChoice::Ask,
            _ => continue,
        };
        let key = server_key(host).map(|(key, _)| key);
        if let Some(server) = servers.iter_mut().find(|s| Some(&s.key) == key.as_ref()) {
            server.external_content = Some(choice);
        }
    }
}
