//! The download of the public server list.

use super::*;

impl ClientHandle {
    /// The rows of the public server list, or `None` when it did not come. No
    /// listed server is asked anything.
    pub(crate) async fn public_list(&self) -> Option<Vec<owncord_transport::ListedRow>> {
        match self
            .inner
            .broker
            .server_list(crate::server_list::LIST_URL)
            .await
        {
            Ok(rows) => Some(rows),
            Err(error) => {
                tracing::warn!(?error, "the server list did not come");
                None
            }
        }
    }
}
