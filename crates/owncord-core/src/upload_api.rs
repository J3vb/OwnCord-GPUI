//! The upload routes a session's files go through (api.md "POST
//! /api/v1/uploads", "DELETE /api/v1/uploads/{id}", D-213). Production sends
//! over the pinned transport, tests use the fake server's store.

use std::sync::Arc;
use std::sync::atomic::AtomicU64;

use owncord_proto::payloads::UploadReply;
use owncord_transport::{PicturePlace, Transport, UploadBody, UploadError};
use secrecy::SecretString;

use crate::connection::BoxFuture;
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
#[derive(Clone)]
pub struct RestUploads {
    transport: Arc<Transport>,
    token: SecretString,
}

impl std::fmt::Debug for RestUploads {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RestUploads").finish_non_exhaustive()
    }
}

impl RestUploads {
    /// The upload routes of the server of `transport`, authorised by
    /// `token`.
    pub fn new(transport: Arc<Transport>, token: SecretString) -> Self {
        Self { transport, token }
    }
}

impl UploadSource for RestUploads {
    fn upload(
        &self,
        name: String,
        body: UploadBody,
        sent: Arc<AtomicU64>,
    ) -> BoxFuture<'static, Result<UploadReply, UploadError>> {
        let this = self.clone();
        Box::pin(async move { this.transport.upload(&name, body, &this.token, sent).await })
    }

    fn withdraw(&self, id: String) -> BoxFuture<'static, Result<(), ApiError>> {
        let this = self.clone();
        Box::pin(async move { Ok(this.transport.withdraw_upload(&id, &this.token).await?) })
    }

    fn set_picture(
        &self,
        place: PicturePlace,
        body: Option<UploadBody>,
    ) -> BoxFuture<'static, Result<(), UploadError>> {
        let this = self.clone();
        Box::pin(async move {
            match body {
                Some(body) => this.transport.set_picture(place, body, &this.token).await,
                None => this.transport.remove_picture(place, &this.token).await,
            }
        })
    }
}
