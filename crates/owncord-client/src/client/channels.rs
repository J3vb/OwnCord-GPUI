//! Channels: the viewer's consent for an age-restricted one.

use super::*;
use crate::channel_error::ChannelError;

impl ClientHandle {
    /// The viewer agrees to view age-restricted `channel` of `session`, or
    /// takes that back. The server keeps the choice for the account. The
    /// channel opens (its row in the tree says so) once the server has it,
    /// before this answers.
    ///
    /// # Errors
    ///
    /// [`ChannelError`]; the channel then stays as it was. Also when the
    /// viewer withdrew on another device at the same moment.
    pub async fn set_age_consent(
        &self,
        session: SessionId,
        channel: ChannelId,
        agreed: bool,
    ) -> Result<(), ChannelError> {
        let rx = self
            .session_handle(session)?
            .set_age_consent(channel, agreed)
            .map_err(ClientError::from)?;
        match rx.await {
            Ok(result) => Ok(result?),
            Err(_) => Err(ChannelError::Client(ClientError::NoSession)),
        }
    }
}
