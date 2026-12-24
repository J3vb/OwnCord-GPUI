//! `Places`: where the reader left each conversation this run (UI-51,
//! D-274).
//!
//! Kept beside the drafts, so it outlives a window that closed to the tray.
//! Nothing observes this entity.

use std::collections::HashMap;

use gpui::Pixels;
use owncord_client::types::{ChannelId, MessageKey, SessionId};

/// Where the reader is, by message rather than by index or pixel.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Anchor {
    /// The row at the top of the viewport.
    pub key: MessageKey,
    /// How far into that row the viewport starts.
    pub offset: Pixels,
}

/// The place in each conversation the reader left while scrolled up.
#[derive(Debug, Default)]
pub struct Places(HashMap<(SessionId, ChannelId), Anchor>);

impl Places {
    /// The reader left `channel` at `place`; `None` is its end.
    pub fn set(&mut self, session: SessionId, channel: ChannelId, place: Option<Anchor>) {
        match place {
            Some(place) => self.0.insert((session, channel), place),
            None => self.0.remove(&(session, channel)),
        };
    }

    /// Takes the place in `channel`: it is used once.
    pub fn take(&mut self, session: SessionId, channel: ChannelId) -> Option<Anchor> {
        self.0.remove(&(session, channel))
    }

    /// The sign-in is over.
    pub fn session_ended(&mut self, session: SessionId) {
        self.0.retain(|(s, _), _| *s != session);
    }
}

#[cfg(test)]
mod tests {
    use gpui::px;
    use owncord_client::types::MessageId;

    use super::*;

    #[test]
    fn a_place_is_used_once_and_goes_with_its_sign_in() {
        let session = |id| SessionId::new(id).unwrap();
        let channel = ChannelId::new(7).unwrap();
        let place = Anchor {
            key: MessageKey::Server(MessageId::new(40).unwrap()),
            offset: px(12.),
        };
        let mut p = Places::default();
        p.set(session(1), channel, Some(place));
        assert_eq!(p.take(session(2), channel), None);
        assert_eq!(p.take(session(1), channel), Some(place));
        assert_eq!(p.take(session(1), channel), None);

        p.set(session(1), channel, Some(place));
        p.set(session(2), channel, Some(place));
        p.session_ended(session(1));
        assert_eq!(p.take(session(1), channel), None);
        p.set(session(2), channel, None);
        assert_eq!(p.take(session(2), channel), None);
    }
}
