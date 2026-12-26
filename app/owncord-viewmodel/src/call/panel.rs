//! What the voice panel above the user bar shows (UI-11): the call's phase,
//! its quality and its timer.
//!
//! The call timer's format follows J3vb/OwnCord (AGPL-3.0)
//! `Client/src/lib/text/duration.ts` (`formatDuration`).

use std::time::Duration;

use owncord_client::types::{CallMedia, ChannelId, SessionId, UserId, VoiceError};

/// Why the held call has no media.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallFailure {
    /// The room could not be joined.
    JoinFailed,
    /// The room was lost and could not be joined again.
    Lost,
    /// End-to-end encryption could not be set up.
    NotSecured,
    /// The media server ended the call.
    Disconnected,
}

/// Row 1 of the voice panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PanelPhase {
    /// Joining: the token or the room is still on its way.
    Connecting,
    /// Joining: whoever holds the call's key does not answer.
    Waiting(UserId),
    /// In the room, the call key not in use yet.
    Securing,
    /// In the room with the call key: "Voice connected".
    Connected,
    /// The media connection is being won back.
    Reconnecting,
    /// The call has no media; the user can leave.
    Failed(CallFailure),
}

/// What the voice panel shows (UI-11).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VoicePanel {
    /// The session of the call.
    pub session: SessionId,
    /// The voice channel.
    pub channel: ChannelId,
    /// Row 1.
    pub phase: PanelPhase,
    /// The Secured chip: the engine reports the call key in use (E2E-5:
    /// never before).
    pub secured: bool,
    /// How many people's sound arrives and does not decrypt.
    pub not_decrypted: usize,
    /// Time since the user joined this channel (the call timer).
    pub elapsed: Duration,
    /// Round trip to the media server, when the engine reported one.
    pub ping_ms: Option<u32>,
}

/// How good a call's connection is, worst last (the current client's
/// `connectionStats.ts`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum CallQuality {
    /// "Good".
    Good,
    /// "Fair".
    Fair,
    /// "Poor".
    Poor,
    /// "Bad".
    Bad,
}

/// The top bar's ping (UI-58).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CallPing {
    /// Round trip in milliseconds.
    pub ms: u32,
    /// The worst of the round trip's, the packet loss's and the jitter's
    /// level.
    pub quality: CallQuality,
}

/// As good as the worst of `media`'s signals.
pub(crate) fn quality(media: &CallMedia) -> CallQuality {
    level(media.rtt_ms.unwrap_or(0), [100, 200, 400])
        .max(level(u32::from(media.loss_permille), [10, 50, 100]))
        .max(level(u32::from(media.jitter_ms), [20, 50, 100]))
}

fn level(value: u32, [good, fair, poor]: [u32; 3]) -> CallQuality {
    if value < good {
        CallQuality::Good
    } else if value < fair {
        CallQuality::Fair
    } else if value < poor {
        CallQuality::Poor
    } else {
        CallQuality::Bad
    }
}

/// The call timer: `mm:ss` under an hour, then `hh:mm:ss`, as the current
/// client's padded `formatDuration`.
pub fn format_call_timer(elapsed: Duration) -> String {
    let total = elapsed.as_secs();
    let (h, m, s) = (total / 3600, total / 60 % 60, total % 60);
    if h > 0 {
        format!("{h:02}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

pub(super) fn failure(error: Option<&VoiceError>, was_connected: bool) -> CallFailure {
    match error {
        Some(VoiceError::E2ee(_) | VoiceError::HolderRefused(_)) => CallFailure::NotSecured,
        Some(VoiceError::Connect) if was_connected => CallFailure::Lost,
        Some(VoiceError::Connect) => CallFailure::JoinFailed,
        _ => CallFailure::Disconnected,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_timer_reads_like_the_current_client() {
        let f = |s| format_call_timer(Duration::from_secs(s));
        assert_eq!(f(0), "00:00");
        assert_eq!(f(5), "00:05");
        assert_eq!(f(61), "01:01");
        assert_eq!(f(12 * 60 + 41), "12:41");
        assert_eq!(f(3599), "59:59");
        assert_eq!(f(3600), "01:00:00");
        assert_eq!(f(36_000 + 62), "10:01:02");
    }
}
