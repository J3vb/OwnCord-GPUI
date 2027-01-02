//! Sending a REST request and reading the body of its reply. Each reply that
//! is of no use is logged: which it was and why, not what it held (LOG-1).

use std::fmt::Display;

use owncord_transport::{TransportError, read_reply};
use serde_json::Value;

use crate::api::BoxFuture;
use crate::error::ApiError;

/// What the request `sent` answers, as `read` reads the body.
pub(crate) fn answer<T>(
    sent: impl Future<Output = Result<Vec<u8>, TransportError>> + Send + 'static,
    read: impl FnOnce(&[u8]) -> Result<T, ApiError> + Send + 'static,
) -> BoxFuture<'static, Result<T, ApiError>> {
    Box::pin(async move { read(&sent.await?) })
}

/// Makes the change `sent`, whose reply says nothing more.
pub(crate) fn done(
    sent: impl Future<Output = Result<Vec<u8>, TransportError>> + Send + 'static,
) -> BoxFuture<'static, Result<(), ApiError>> {
    answer(sent, |_| Ok(()))
}

/// Reads `body`, the reply `what`.
pub(crate) fn read<T: serde::de::DeserializeOwned>(
    what: &'static str,
    body: &[u8],
) -> Result<T, ApiError> {
    Ok(read_reply(what, body)?)
}

/// The field `key` of the reply `what`, as `f` reads it.
pub(crate) fn field<'a, T>(
    what: &'static str,
    reply: &'a Value,
    key: &str,
    f: impl FnOnce(&'a Value) -> Option<T>,
) -> Result<T, ApiError> {
    (reply.get(key).and_then(f)).ok_or_else(|| unusable(what, format_args!("no usable {key}")))
}

/// The reply `what` is of no use, and `why`.
pub(crate) fn unusable(what: &'static str, why: impl Display) -> ApiError {
    tracing::warn!(what, error = %why, "a reply could not be read");
    ApiError::BadReply
}
