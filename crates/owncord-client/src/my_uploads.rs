//! The user's own files on a server: how much they take, a list of them,
//! and removing one (Settings > My uploads).
//!
//! As [`crate::account`], the calls hold the transport and token their
//! session had when they were made.

use std::sync::Arc;

use owncord_core::history::path_encode;
use owncord_core::search::query_encode;
use owncord_proto::RestErrorCode;
use owncord_transport::{Transport, TransportError};
use secrecy::SecretString;

use crate::account::BoxFuture;

pub use owncord_proto::payloads::{StorageUsage, UploadState, UploadedFile, UploadsReply};

/// Files per page.
pub const PAGE: u32 = 50;

/// Longest file name search the server takes.
pub const MAX_NAME_SEARCH_CHARS: usize = 100;

/// A call about the user's files failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum UploadsError {
    /// The file is gone already, or not the user's.
    #[error("no such file")]
    Gone,
    /// The file is a picture in use (profile, banner, group).
    #[error("the file is in use")]
    InUse,
    /// The connection failed or the reply was unusable.
    #[error("the request failed")]
    Failed,
}

/// The order of the list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UploadSort {
    /// Newest first.
    #[default]
    Newest,
    /// Largest first.
    Largest,
}

/// Which files to list.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct UploadQuery {
    /// The order.
    pub sort: UploadSort,
    /// Text in the file name; empty for all files.
    pub name: String,
    /// The `next_cursor` of the page before; `None` for the first page.
    pub cursor: Option<String>,
}

impl UploadQuery {
    fn path(&self) -> String {
        let sort = match self.sort {
            UploadSort::Newest => "newest",
            UploadSort::Largest => "largest",
        };
        let mut path = format!("/api/v1/users/me/uploads?sort={sort}&limit={PAGE}");
        let name: String = self.name.chars().take(MAX_NAME_SEARCH_CHARS).collect();
        if !name.is_empty() {
            path.push_str(&format!("&q={}", query_encode(&name)));
        }
        if let Some(cursor) = &self.cursor {
            path.push_str(&format!("&cursor={}", query_encode(cursor)));
        }
        path
    }
}

/// The calls. [`MyUploads`] is the production implementation; tests use a
/// fake.
pub trait UploadsApi: Send + Sync + 'static {
    /// What the user's files take, and may take.
    fn usage(&self) -> BoxFuture<'_, Result<StorageUsage, UploadsError>>;
    /// One page of files.
    fn list(&self, query: UploadQuery) -> BoxFuture<'_, Result<UploadsReply, UploadsError>>;
    /// Removes the file `id`, also from the message that holds it.
    fn remove(&self, id: String) -> BoxFuture<'_, Result<(), UploadsError>>;
}

/// The calls over a session's transport and token.
pub struct MyUploads {
    transport: Arc<Transport>,
    token: SecretString,
}

impl std::fmt::Debug for MyUploads {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("MyUploads { token: [redacted] }")
    }
}

impl MyUploads {
    /// The files of the account `token` signs in.
    #[must_use]
    pub fn new(transport: Arc<Transport>, token: SecretString) -> Self {
        Self { transport, token }
    }

    async fn read<T: serde::de::DeserializeOwned>(
        &self,
        what: &str,
        path: &str,
    ) -> Result<T, UploadsError> {
        let body = (self.transport)
            .get(path, Some(&self.token), None)
            .await
            .map_err(|e| refused(&e))?;
        std::str::from_utf8(&body)
            .ok()
            .and_then(|text| owncord_proto::decode_json(what, text).ok())
            .ok_or(UploadsError::Failed)
    }
}

fn refused(e: &TransportError) -> UploadsError {
    match e {
        // A server or proxy without the route answers 404 with no code.
        TransportError::Http {
            status: 404,
            api_code: Some(RestErrorCode::NotFound),
        } => UploadsError::Gone,
        TransportError::Http { status: 409, .. } => UploadsError::InUse,
        _ => UploadsError::Failed,
    }
}

impl UploadsApi for MyUploads {
    fn usage(&self) -> BoxFuture<'_, Result<StorageUsage, UploadsError>> {
        Box::pin(self.read("storage usage", "/api/v1/users/me/storage"))
    }

    fn list(&self, query: UploadQuery) -> BoxFuture<'_, Result<UploadsReply, UploadsError>> {
        Box::pin(async move { self.read("uploads", &query.path()).await })
    }

    fn remove(&self, id: String) -> BoxFuture<'_, Result<(), UploadsError>> {
        Box::pin(async move {
            let path = format!("/api/v1/users/me/uploads/{}", path_encode(&id));
            (self.transport)
                .delete(&path, Some(&self.token), None)
                .await
                .map(drop)
                .map_err(|e| refused(&e))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_query_is_encoded_and_cut_to_the_servers_limit() {
        let mut q = UploadQuery {
            sort: UploadSort::Largest,
            name: "a&b c".into(),
            cursor: Some("x=/1".into()),
        };
        assert_eq!(
            q.path(),
            "/api/v1/users/me/uploads?sort=largest&limit=50&q=a%26b+c&cursor=x%3D%2F1"
        );
        q.name = "é".repeat(120);
        q.cursor = None;
        assert_eq!(q.path().matches("%C3%A9").count(), 100);
    }

    #[test]
    fn only_the_servers_own_not_found_means_gone() {
        let http = |status, api_code| TransportError::Http { status, api_code };
        let gone = http(404, Some(RestErrorCode::NotFound));
        assert_eq!(refused(&gone), UploadsError::Gone);
        assert_eq!(refused(&http(404, None)), UploadsError::Failed);
        assert_eq!(refused(&http(409, None)), UploadsError::InUse);
        assert_eq!(refused(&http(500, None)), UploadsError::Failed);
    }
}
