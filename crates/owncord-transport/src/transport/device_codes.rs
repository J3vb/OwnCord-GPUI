//! The calls of a QR code sign-in, on the side of the device that has no
//! session yet.

use owncord_proto::payloads::{
    DeviceCodeOpened, DeviceCodeOutcome, DeviceCodePoll, DeviceCodePollRequest,
};
use owncord_proto::{DecodeError, DecodeErrorKind, decode_json};
use secrecy::SecretString;

use super::Transport;
use super::sign_in::utf8;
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
        Ok(decode_json("device code", utf8("device code", &body)?)?)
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
        let reply: DeviceCodePoll = decode_json("device code", utf8("device code", &body)?)?;
        reply
            .into_outcome()
            .ok_or_else(|| DecodeError::new("device code", DecodeErrorKind::Shape, "").into())
    }
}
