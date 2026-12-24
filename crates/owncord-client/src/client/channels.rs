//! Channels: the viewer's consent for an age-restricted one, and what those
//! who manage them change.

use owncord_core::ChannelOp;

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

    /// Changes the channels or categories of `session`'s server. The new
    /// tree comes through the deltas, as it does for everybody else.
    ///
    /// # Errors
    ///
    /// [`ChannelError`]; nothing changed then, unless it is
    /// [`ChannelError::Failed`] (the answer may be what was lost).
    pub async fn manage_channels(
        &self,
        session: SessionId,
        op: ChannelOp,
    ) -> Result<(), ChannelError> {
        let own_room = matches!(op, ChannelOp::EditRoom { .. });
        let rx = self
            .session_handle(session)?
            .manage_channels(op)
            .map_err(ClientError::from)?;
        match rx.await {
            Ok(Err(e)) if own_room => Err(ChannelError::of_room(e)),
            Ok(result) => Ok(result?),
            Err(_) => Err(ChannelError::Client(ClientError::NoSession)),
        }
    }
}
