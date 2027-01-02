//! How a REST call of the session is repeated, and how many run at a time.

use super::FETCH_RETRY_DELAYS;
use crate::error::ApiError;
use owncord_transport::TransportError;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Semaphore;

/// The longest a read waits for a slot.
const SLOT_WAIT: Duration = Duration::from_secs(10);

/// The answer of `call`, asked again after each of [`FETCH_RETRY_DELAYS`]
/// while its error is retryable.
pub(super) async fn with_retries<T, F, Fut>(mut call: F) -> Result<T, ApiError>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<T, ApiError>>,
{
    let mut result = call().await;
    for delay in FETCH_RETRY_DELAYS {
        if !result.as_ref().is_err_and(ApiError::is_retryable) {
            break;
        }
        tokio::time::sleep(delay).await;
        result = call().await;
    }
    result
}

/// The answer of `call`, made in a slot among `calls` that it waits for; it is
/// not made when none is free within [`SLOT_WAIT`].
pub(super) async fn in_slot<T>(
    calls: Arc<Semaphore>,
    call: impl Future<Output = Result<T, ApiError>>,
) -> Result<T, ApiError> {
    let Ok(Ok(_slot)) = tokio::time::timeout(SLOT_WAIT, calls.acquire_owned()).await else {
        return Err(ApiError::Transport(TransportError::Closed));
    };
    call.await
}
