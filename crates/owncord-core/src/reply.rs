//! Reading the body of a REST reply. Each one that is of no use is logged
//! here: which it was and why, not what it held (LOG-1).

use std::fmt::Display;

use owncord_proto::decode_json;
use serde_json::Value;

use crate::error::ApiError;

/// Reads `body`, the reply `what`.
pub(crate) fn read<T: serde::de::DeserializeOwned>(
    what: &'static str,
    body: &[u8],
) -> Result<T, ApiError> {
    let text = std::str::from_utf8(body).map_err(|_| unusable(what, "it is no text"))?;
    decode_json(what, text).map_err(|e| unusable(what, e))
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
