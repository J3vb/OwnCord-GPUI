//! The upload routes a session's files go through (api.md "POST
//! /api/v1/uploads", "DELETE /api/v1/uploads/{id}", D-213). Production sends
//! over the pinned transport, tests use the fake server's store.

use std::sync::Arc;
use std::sync::atomic::AtomicU64;

use owncord_proto::payloads::UploadReply;
use owncord_transport::{PicturePlace, RestCalls, UploadBody, UploadError};

use crate::api::BoxFuture;
use crate::error::ApiError;

/// The upload routes.
pub trait UploadSource: Send + Sync + 'static {
    /// Uploads `body` as `name`, adding every byte sent to `sent`. Dropping
    /// the future ends the transfer.
    fn upload(
        &self,
        name: String,
        body: UploadBody,
        sent: Arc<AtomicU64>,
    ) -> BoxFuture<'static, Result<UploadReply, UploadError>>;

    /// Deletes an upload no message holds.
    fn withdraw(&self, id: String) -> BoxFuture<'static, Result<(), ApiError>>;

    /// Uploads `body` as the picture at `place`, or removes the one there
    /// with `None`.
    fn set_picture(
        &self,
        place: PicturePlace,
        body: Option<UploadBody>,
    ) -> BoxFuture<'static, Result<(), UploadError>>;
}

/// A session without the upload routes: every upload fails.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoUploads;

impl UploadSource for NoUploads {
    fn upload(
        &self,
        _name: String,
        _body: UploadBody,
        _sent: Arc<AtomicU64>,
    ) -> BoxFuture<'static, Result<UploadReply, UploadError>> {
        Box::pin(async { Err(UploadError::Network) })
    }

    fn withdraw(&self, _id: String) -> BoxFuture<'static, Result<(), ApiError>> {
        Box::pin(async { Err(ApiError::Unavailable) })
    }

    fn set_picture(
        &self,
        _place: PicturePlace,
        _body: Option<UploadBody>,
    ) -> BoxFuture<'static, Result<(), UploadError>> {
        Box::pin(async { Err(UploadError::Network) })
    }
}

/// The upload routes over the pinned transport.
#[derive(Debug, Clone)]
pub struct RestUploads {
    calls: RestCalls,
}

impl RestUploads {
    /// The upload routes, called with `calls`.
    pub fn new(calls: RestCalls) -> Self {
        Self { calls }
    }
}

impl UploadSource for RestUploads {
    fn upload(
        &self,
        name: String,
        body: UploadBody,
        sent: Arc<AtomicU64>,
    ) -> BoxFuture<'static, Result<UploadReply, UploadError>> {
        let calls = self.calls.clone();
        Box::pin(async move { (calls.transport().upload(&name, body, calls.token(), sent)).await })
    }

    fn withdraw(&self, id: String) -> BoxFuture<'static, Result<(), ApiError>> {
        let calls = self.calls.clone();
        Box::pin(async move { Ok((calls.transport().withdraw_upload(&id, calls.token())).await?) })
    }

    fn set_picture(
        &self,
        place: PicturePlace,
        body: Option<UploadBody>,
    ) -> BoxFuture<'static, Result<(), UploadError>> {
        let calls = self.calls.clone();
        Box::pin(async move {
            let (transport, token) = (calls.transport(), calls.token());
            match body {
                Some(body) => transport.set_picture(place, body, token).await,
                None => transport.remove_picture(place, token).await,
            }
        })
    }
}
