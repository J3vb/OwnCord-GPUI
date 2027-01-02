//! The test modes of a shared screen: how it goes out in place of what its
//! own mode asks for.
//!
//! The modes are those of the current client (J3vb/OwnCord
//! `Client/src/lib/voice/shareFlags.ts`, AGPL-3.0).

use crate::screen::ShareMode;

/// What gives way in a shared screen when the connection is short.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GivesWay {
    /// Pictures are left out.
    Rate,
    /// The picture gets smaller.
    Size,
    /// A part of both.
    Both,
}

/// One test mode. The size, the rate and the most to send stay those of the
/// share.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ShareTest {
    /// What the encoder takes the pictures for: still text or moving ones.
    pub content: ShareMode,
    /// What gives way.
    pub gives_way: GivesWay,
}

impl ShareTest {
    /// Each test mode as the settings name it. Every other word is no test.
    pub const MODES: [(&'static str, Self); 6] = {
        const fn mode(content: ShareMode, gives_way: GivesWay) -> ShareTest {
            ShareTest { content, gives_way }
        }
        use GivesWay::{Both, Rate, Size};
        use ShareMode::{Detail, Motion};
        [
            ("detail-resolution", mode(Detail, Rate)),
            ("detail-balanced", mode(Detail, Both)),
            ("detail-framerate", mode(Detail, Size)),
            ("motion-resolution", mode(Motion, Rate)),
            ("motion-balanced", mode(Motion, Both)),
            ("motion-framerate", mode(Motion, Size)),
        ]
    };

    /// The mode the settings name `word`.
    #[must_use]
    pub fn from_setting(word: &str) -> Option<Self> {
        let mode = Self::MODES.iter().find(|(name, _)| *name == word);
        mode.map(|(_, test)| *test)
    }
}
