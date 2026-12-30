//! How the current client shares a screen, after J3vb/OwnCord (AGPL-3.0)
//! `Client/src/lib/voice/videoShareModes.ts`: what was never saved there
//! follows from the rest.

/// The switches: our setting, and the name of theirs.
pub(super) const SWITCHES: [(&str, &str); 3] = [
    ("voice.share_cursor", "screenShareCursor"),
    ("voice.share_copy", "screenShareBackupLayer"),
    ("voice.share_windows_picker", "screenShareWindowsPicker"),
];

/// The saved choices, as they were written.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Share {
    pub(super) mode: Option<String>,
    pub(super) quality: Option<String>,
    /// Pictures a second.
    pub(super) fps: Option<u64>,
}

impl Share {
    /// With what moving pictures bring. Crisp text brings our defaults.
    pub(super) fn filled(mut self) -> Self {
        // It hides 120, and shares with 60 then.
        self.fps = self.fps.map(|fps| fps.min(60));
        let motion = match self.mode.as_deref() {
            Some("motion") => true,
            Some("detail") => false,
            // Saved before there was a mode.
            _ => self.fps == Some(60),
        };
        if motion {
            self.mode = Some("motion".to_owned());
            self.quality.get_or_insert_with(|| "medium".to_owned());
            self.fps.get_or_insert(60);
        }
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_not_saved_follows_from_the_rest() {
        let share = |mode: Option<&str>, quality: Option<&str>, fps| Share {
            mode: mode.map(str::to_owned),
            quality: quality.map(str::to_owned),
            fps,
        };
        let (motion, detail) = (Some("motion"), Some("detail"));
        for (saved, want) in [
            // Only the mode, only the rate, all three.
            (
                share(motion, None, None),
                share(motion, Some("medium"), Some(60)),
            ),
            (
                share(None, None, Some(120)),
                share(motion, Some("medium"), Some(60)),
            ),
            (
                share(motion, Some("source"), Some(15)),
                share(motion, Some("source"), Some(15)),
            ),
            // Crisp text keeps what it had.
            (
                share(detail, Some("high"), Some(60)),
                share(detail, Some("high"), Some(60)),
            ),
            (share(detail, None, None), share(detail, None, None)),
            (share(None, None, Some(30)), share(None, None, Some(30))),
            (share(None, None, None), share(None, None, None)),
        ] {
            assert_eq!(saved.filled(), want);
        }
    }
}
