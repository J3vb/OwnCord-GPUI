// Ported from J3vb/OwnCord (AGPL-3.0),
// Client/src-tauri/crates/owncord-parse/src/server_list.rs and
// Client/src-tauri/src/external_content.rs at
// 4d5402b30524e021e681806a4991361b542128a1.

//! The public list of servers, reduced to its typed rows. The list is other
//! people's text: whoever shows a row checks every value of it first.

use serde::Deserialize;

use super::cache::Reservation;
use super::fetch::Want;
use super::{Broker, Failure};

/// Names the app without its version: only the list's own host is asked.
pub(super) const LIST_USER_AGENT: &str = "OwnCord";

/// Never opened as a partition, so nothing of the list is kept here.
const NO_PARTITION: &str = "server-list";

/// The list format this build reads.
const SCHEMA: u32 = 1;
/// A longer list is cut here.
const MAX_SERVERS: usize = 5000;

/// One row of the list, as it came.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[allow(missing_docs, reason = "the names are those of the list's own format")]
pub struct ListedRow {
    pub host: String,
    pub name: String,
    pub description: String,
    pub tags: Vec<String>,
    pub languages: Vec<String>,
    pub region: String,
    pub registration: String,
    pub cert_sha256: String,
    pub protocol_epoch: u32,
    pub status: String,
}

#[derive(Deserialize)]
struct Document {
    schema: u32,
    servers: Vec<serde_json::Value>,
}

/// The rows of `body`, or `None` when it is not a list of this format. A row
/// with a missing or mistyped field is left out; the others still count.
#[must_use]
pub fn parse_server_list(body: &[u8]) -> Option<Vec<ListedRow>> {
    let document: Document = serde_json::from_slice(body).ok()?;
    if document.schema != SCHEMA {
        return None;
    }
    let rows = document.servers.into_iter().take(MAX_SERVERS);
    Some(
        rows.filter_map(|row| serde_json::from_value(row).ok())
            .collect(),
    )
}

impl Broker {
    /// The rows of the server list at `url`. The list belongs to no server:
    /// nothing of it is cached here, and it shares no connection with one.
    ///
    /// # Errors
    ///
    /// A [`Failure`] class; [`Failure::WrongType`] for a file that is not a
    /// list of the format this build reads.
    pub async fn server_list(&self, url: &str) -> Result<Vec<ListedRow>, Failure> {
        let deadline = self.limits.list_deadline;
        let fetched = tokio::time::timeout(deadline, async {
            let _permit = (self.gate.acquire().await).map_err(|_| Failure::Unavailable)?;
            let mut reservation = Reservation {
                budget: &self.in_flight,
                held: 0,
            };
            self.follow(NO_PARTITION, 0, url, Want::List, deadline, &mut reservation)
                .await
        })
        .await
        .map_err(|_| Failure::Unavailable)??;
        parse_server_list(&fetched.body).ok_or(Failure::WrongType)
    }
}
