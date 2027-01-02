//! The calls of a QR code sign-in, on the side of the device that has no
//! session yet.

use owncord_proto::payloads::{
    DeviceCodeClaimed, DeviceCodeOpened, DeviceCodeOutcome, DeviceCodePoll, DeviceCodePollRequest,
    DeviceCodeScan,
};
use owncord_proto::{DecodeError, DecodeErrorKind};
use secrecy::SecretString;

use super::Transport;
use crate::calls::read_reply;
use crate::error::SignInError;

impl Transport {
    /// Opens a request to be signed in by another device
    /// (`POST /api/v1/auth/device-code`).
    ///
    /// # Errors
    ///
    /// As [`Self::login`]; a server without the route answers 404.
    pub async fn open_device_code(&self) -> Result<DeviceCodeOpened, SignInError> {
        let nothing = serde_json::Map::new();
        let body = self
            .post_sign_in("/api/v1/auth/device-code", &nothing, None)
            .await?;
        Ok(read_reply("device code", &body)?)
    }

    /// Joins the request behind the `code` a signed-in device shows
    /// (`POST /api/v1/auth/device-code/claim`). A code can be joined once.
    ///
    /// # Errors
    ///
    /// As [`Self::login`]; a code that is over or used answers 404.
    pub async fn claim_device_code(
        &self,
        code: SecretString,
    ) -> Result<DeviceCodeClaimed, SignInError> {
        let request = DeviceCodeScan { code };
        let body = self
            .post_sign_in("/api/v1/auth/device-code/claim", &request, None)
            .await?;
        let reply: DeviceCodeClaimed = read_reply("device code", &body)?;
        (reply.checked()).ok_or_else(|| unreadable().into())
    }

    /// Asks how the request behind `secret` stands
    /// (`POST /api/v1/auth/device-code/poll`). An answer with a session is
    /// the last one to ask for: asking again replaces that session.
    ///
    /// # Errors
    ///
    /// As [`Self::login`]; a request that is over answers 404.
    pub async fn poll_device_code(
        &self,
        secret: SecretString,
    ) -> Result<DeviceCodeOutcome, SignInError> {
        let request = DeviceCodePollRequest { secret };
        let body = self
            .post_sign_in("/api/v1/auth/device-code/poll", &request, None)
            .await?;
        let reply: DeviceCodePoll = read_reply("device code", &body)?;
        reply.into_outcome().ok_or_else(|| unreadable().into())
    }
}

/// A reply that lacks what its kind needs.
fn unreadable() -> DecodeError {
    DecodeError::new("device code", DecodeErrorKind::Shape, "")
}
