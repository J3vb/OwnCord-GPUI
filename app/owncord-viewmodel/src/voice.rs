//! Voice view models (D-27, UI-11, UI-13, UI-14): the call panel above the
//! user bar, the user's own mute and deafen, and who is in which voice
//! channel of the channel tree.
//!
//! The mute and deafen policy and the call timer's format follow J3vb/OwnCord
//! (AGPL-3.0) `Client/src/pages/main-page/VoiceCallbacks.ts`
//! (`onMuteToggle`, `onDeafenToggle`), `Client/src/lib/text/duration.ts`
//! (`formatDuration`) and `Client/src/features/channels/voiceChannelClick.ts`
//! (a click on the channel the user is in does not join again).

mod identity_ask;
mod sharing;
mod watch_next;
mod why_off;

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

use owncord_client::types::{
    CallMedia, CallStatus, CameraState, ChannelId, EngineState, ScreenShareState, SessionId,
    SharedSound, SoundShareState, UserId, VoiceError, VoiceQuality, VoiceStateRow, VoiceWatching,
    WsErrorCode,
};

use crate::call_link::{CallLink, Pings};
use crate::calls::call_channel;
use crate::channel_tree::{ModeratorAct, Silence, VoiceParticipant};
use crate::identity::CallIdentity;
use crate::voice_sounds::CallView;

pub use identity_ask::{IdentityAsk, JoinBy};
pub use why_off::{CallExtra, WhyOff};

/// One change of the user's own voice controls, sent to the client in
/// order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VoiceControl {
    /// Mute or unmute the microphone.
    Mute(bool),
    /// Deafen or undeafen.
    Deafen(bool),
}

/// A moderator's mute or deafen of this user in the held call (the
/// server's row); the user cannot lift either.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Moderation {
    /// Muted by a moderator.
    pub muted: bool,
    /// Deafened by a moderator.
    pub deafened: bool,
}

/// Push-to-talk as the call shows it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Talk {
    /// Not in use: the sensitivity decides when the microphone sends.
    #[default]
    Off,
    /// The key holds the microphone open.
    Open,
    /// The microphone waits for the key.
    Closed,
}

/// What the user's own microphone is doing, for its button: the first that
/// applies, as the current client's `micControlState` orders them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OwnMic {
    /// Muted by a moderator.
    MutedByModerator,
    /// In the AFK channel, where nobody speaks.
    AfkLocked,
    /// The user has no right to speak in the channel.
    NotAllowed,
    /// No microphone of this computer works: the user only listens.
    NoMicrophone,
    /// Muted by the user.
    Muted,
    /// Closed until the push-to-talk key goes down.
    WaitsForKey,
    /// The user's to speak with.
    Open,
}

impl OwnMic {
    /// Whether nothing the user presses opens it.
    #[must_use]
    pub fn locked(self) -> bool {
        matches!(
            self,
            Self::MutedByModerator | Self::AfkLocked | Self::NotAllowed | Self::NoMicrophone
        )
    }

    /// Whether speaking, or the push-to-talk key, is heard.
    #[must_use]
    pub fn is_users(self) -> bool {
        matches!(self, Self::WaitsForKey | Self::Open)
    }
}

/// The user's own mute and deafen (the user bar's buttons). They hold in
/// and out of a call and carry into the next one (D-59).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SelfVoice {
    muted: bool,
    deafened: bool,
    /// The user had muted before deafening: undeafening keeps that mute.
    muted_before_deafen: bool,
}

impl SelfVoice {
    /// The controls an earlier run saved. A deafen mutes, as the deafen
    /// button does.
    pub fn saved(muted: bool, deafened: bool, muted_before_deafen: bool) -> Self {
        Self {
            muted: muted || deafened,
            deafened,
            muted_before_deafen,
        }
    }

    /// These controls and `other` together: what either has off stays off.
    #[must_use]
    pub fn joined(self, other: Self) -> Self {
        Self {
            muted: self.muted || other.muted,
            deafened: self.deafened || other.deafened,
            muted_before_deafen: self.muted_before_deafen
                || other.muted_before_deafen
                || (self.muted && !self.deafened && other.deafened),
        }
    }

    /// Undeafening keeps the mute.
    pub fn muted_before_deafen(&self) -> bool {
        self.muted_before_deafen
    }

    /// The microphone is muted (deafening mutes it too).
    pub fn muted(&self) -> bool {
        self.muted
    }

    /// Deafened.
    pub fn deafened(&self) -> bool {
        self.deafened
    }

    /// The mic button: unmuting while deafened also undeafens. Nothing
    /// changes under a moderator's mute.
    pub fn toggle_mute(&mut self, moderation: Moderation) -> Vec<VoiceControl> {
        if moderation.muted {
            return Vec::new();
        }
        if self.muted {
            self.muted = false;
            let mut out = vec![VoiceControl::Mute(false)];
            if self.deafened && !moderation.deafened {
                self.deafened = false;
                self.muted_before_deafen = false;
                out.push(VoiceControl::Deafen(false));
            }
            out
        } else {
            self.muted = true;
            vec![VoiceControl::Mute(true)]
        }
    }

    /// The deafen button: deafening mutes the microphone too; undeafening
    /// unmutes it again unless the user had muted before. Nothing changes
    /// under a moderator's deafen.
    pub fn toggle_deafen(&mut self, moderation: Moderation) -> Vec<VoiceControl> {
        if moderation.deafened {
            return Vec::new();
        }
        if self.deafened {
            self.deafened = false;
            let mut out = vec![VoiceControl::Deafen(false)];
            // Also under a moderator's mute, which holds by itself: this
            // mute came with the deafen and goes with it.
            if !self.muted_before_deafen {
                self.muted = false;
                out.push(VoiceControl::Mute(false));
            }
            self.muted_before_deafen = false;
            out
        } else {
            self.muted_before_deafen = self.muted;
            self.deafened = true;
            let mut out = vec![VoiceControl::Deafen(true)];
            if !self.muted {
                self.muted = true;
                out.push(VoiceControl::Mute(true));
            }
            out
        }
    }
}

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

fn failure(error: Option<&VoiceError>, was_connected: bool) -> CallFailure {
    match error {
        Some(VoiceError::E2ee(_)) => CallFailure::NotSecured,
        Some(VoiceError::Connect) if was_connected => CallFailure::Lost,
        Some(VoiceError::Connect) => CallFailure::JoinFailed,
        _ => CallFailure::Disconnected,
    }
}

/// Why the last password did not join.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PasswordProblem {
    /// Not the channel's password.
    Wrong,
    /// The server takes no more tries for a while.
    TooManyTries,
    /// No answer came.
    NoAnswer,
}

/// A voice channel that wants its password (UI-59).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PasswordAsk {
    /// The channel's session.
    pub session: SessionId,
    /// The channel.
    pub channel: ChannelId,
    /// A password was sent; its answer is on its way.
    pub sent: bool,
    /// What was wrong with the last one.
    pub problem: Option<PasswordProblem>,
}

/// Mute and deafen toggles allowed per [`TOGGLE_WINDOW`], together: the
/// server takes two `voice_mute` and two `voice_deafen` a second, and one
/// toggle sends at most one of each (the current client's
/// `RateLimiter(2, 1000)`).
pub const TOGGLES_PER_WINDOW: usize = 2;
/// See [`TOGGLES_PER_WINDOW`].
pub const TOGGLE_WINDOW: Duration = Duration::from_secs(1);

/// The call as the panel and the user bar show it.
#[derive(Debug, Default)]
pub struct VoiceCall {
    status: CallStatus,
    /// The session and channel the timer runs for, and since when.
    since: Option<(SessionId, ChannelId, Instant)>,
    controls: SelfVoice,
    /// A moderator's mute or deafen of the user in the call.
    moderation: Moderation,
    /// Everyone else in the call's channel, and how often the server sent
    /// that session's roster again as a whole.
    others: (Arc<BTreeSet<UserId>>, u64),
    /// Everybody in the call's channel who shares a screen.
    sharing: Arc<BTreeSet<UserId>>,
    /// The user, while they are one of those.
    own_share: Option<UserId>,
    /// When the last allowed toggles were pressed.
    toggles: VecDeque<Instant>,
    /// The voice channel names of each session, as its tree last showed
    /// them: the panel names the call's channel whichever server is open.
    names: HashMap<SessionId, HashMap<ChannelId, Arc<str>>>,
    /// The AFK channels of each session, as its tree last showed them.
    afk: HashMap<SessionId, BTreeSet<ChannelId>>,
    /// How many cameras and shared screens a channel takes, where there is a
    /// limit, and how many the call's channel has.
    video_limits: HashMap<SessionId, HashMap<ChannelId, u32>>,
    videos: u32,
    talk: Talk,
    /// The password dialog, while it is up.
    password: Option<PasswordAsk>,
    /// The question where the user's key is kept, while it is up.
    identity_ask: Option<IdentityAsk>,
    /// Whose video goes on the stage once the call of their channel is held.
    watch_next: Option<(SessionId, ChannelId, UserId)>,
    /// The held call's pings.
    pings: Pings,
}

impl VoiceCall {
    /// No call.
    pub fn new() -> Self {
        Self::default()
    }

    /// The status last set.
    pub fn status(&self) -> &CallStatus {
        &self.status
    }

    /// The user's own camera in the held call.
    pub fn camera(&self) -> CameraState {
        match &self.status {
            CallStatus::Held { media, .. } => media.camera,
            _ => CameraState::Off,
        }
    }

    /// The user's own shared screen in the held call, or in the lost one
    /// that is joined again.
    pub fn screen(&self) -> ScreenShareState {
        match &self.status {
            CallStatus::Held { media, .. } => media.screen,
            CallStatus::Joining { resumes, .. } if resumes.screen => ScreenShareState::Starting,
            _ => ScreenShareState::Off,
        }
    }

    /// The music the user shares in the held call, or in the lost one that
    /// is joined again.
    pub fn music(&self) -> SoundShareState {
        match &self.status {
            CallStatus::Held { media, .. } => media.music,
            CallStatus::Joining { resumes, .. } if resumes.music => SoundShareState::Starting,
            _ => SoundShareState::Off,
        }
    }

    /// The others who share music in the held call when it is `session`'s.
    pub fn music_sharers(&self, session: SessionId) -> Vec<UserId> {
        match &self.status {
            CallStatus::Held { owner, media, .. } if owner.session_id == session => {
                let music = (media.shared_sounds.iter()).filter(|s| s.sound == SharedSound::Music);
                music.map(|s| s.user).collect()
            }
            _ => Vec::new(),
        }
    }

    /// Whose screens and music the others in the held call watch and hear.
    pub fn others_watching(&self) -> Arc<[VoiceWatching]> {
        match &self.status {
            CallStatus::Held { media, .. } => Arc::clone(&media.watching),
            _ => Arc::default(),
        }
    }

    /// Whether this client holds the call: then its camera can go on.
    pub fn held(&self) -> bool {
        matches!(self.status, CallStatus::Held { .. })
    }

    /// The user's own mute and deafen.
    pub fn controls(&self) -> SelfVoice {
        self.controls
    }

    /// The user's own mute and deafen, to toggle.
    pub fn controls_mut(&mut self) -> &mut SelfVoice {
        &mut self.controls
    }

    /// A moderator's mute or deafen of the user in the call.
    pub fn moderation(&self) -> Moderation {
        self.moderation
    }

    /// Sets the moderation; returns whether it changed.
    pub fn set_moderation(&mut self, moderation: Moderation) -> bool {
        std::mem::replace(&mut self.moderation, moderation) != moderation
    }

    /// Sets who else is in the call's channel; returns whether it changed.
    pub fn set_others(&mut self, others: BTreeSet<UserId>, resyncs: u64) -> bool {
        if *self.others.0 == others && self.others.1 == resyncs {
            return false;
        }
        self.others = (Arc::new(others), resyncs);
        true
    }

    /// Push-to-talk, as last set.
    pub fn talk(&self) -> Talk {
        self.talk
    }

    /// Sets push-to-talk; returns whether it changed.
    pub fn set_talk(&mut self, talk: Talk) -> bool {
        std::mem::replace(&mut self.talk, talk) != talk
    }

    /// Takes `session`'s AFK channels; returns whether the call is now in
    /// one, or no longer is.
    pub fn set_afk_channels(&mut self, session: SessionId, afk: BTreeSet<ChannelId>) -> bool {
        let before = self.in_afk();
        self.afk.insert(session, afk);
        self.in_afk() != before
    }

    /// The call is in its server's AFK channel.
    fn in_afk(&self) -> bool {
        call_channel(&self.status)
            .is_some_and(|(s, c)| self.afk.get(&s).is_some_and(|afk| afk.contains(&c)))
    }

    /// What the engine reported for the held call.
    fn media(&self) -> Option<&CallMedia> {
        match &self.status {
            CallStatus::Held { media, .. } => Some(media),
            _ => None,
        }
    }

    /// The user's own microphone.
    pub fn own_mic(&self) -> OwnMic {
        if self.moderation.muted {
            OwnMic::MutedByModerator
        } else if self.in_afk() {
            OwnMic::AfkLocked
        } else if self.media().is_some_and(|m| m.listen_only) {
            OwnMic::NotAllowed
        } else if self.media().is_some_and(|m| m.no_microphone) {
            OwnMic::NoMicrophone
        } else if self.controls.muted() {
            OwnMic::Muted
        } else if self.talk == Talk::Closed && self.status != CallStatus::Idle {
            OwnMic::WaitsForKey
        } else {
            OwnMic::Open
        }
    }

    /// The call as its sounds follow it.
    pub fn view(&self) -> CallView {
        CallView {
            place: call_channel(&self.status),
            moved: matches!(
                self.status,
                CallStatus::Joining { moved: true, .. } | CallStatus::Held { moved: true, .. }
            ),
            connected: matches!(&self.status, CallStatus::Held { media, .. }
                if matches!(media.state, Some(EngineState::Connected { .. }))),
            others: Arc::clone(&self.others.0),
            resyncs: self.others.1,
            sharing: Arc::clone(&self.sharing),
            viewers: self.viewers(),
            muted: self.controls.muted(),
            deafened: self.controls.deafened(),
            talk: self.talk,
            can_talk: self.own_mic().is_users(),
        }
    }

    /// Whether a mute or deafen press at `now` may act; one over the
    /// budget is dropped, as the current client drops it.
    pub fn allow_toggle(&mut self, now: Instant) -> bool {
        while self
            .toggles
            .front()
            .is_some_and(|t| now.saturating_duration_since(*t) >= TOGGLE_WINDOW)
        {
            self.toggles.pop_front();
        }
        if self.toggles.len() >= TOGGLES_PER_WINDOW {
            return false;
        }
        self.toggles.push_back(now);
        true
    }

    /// Takes `session`'s voice channel names. Returns whether the call's
    /// channel name changed.
    pub fn set_channel_names(
        &mut self,
        session: SessionId,
        names: HashMap<ChannelId, Arc<str>>,
    ) -> bool {
        let before = self.channel_name();
        self.names.insert(session, names);
        self.channel_name() != before
    }

    /// Forgets an ended session's channel names.
    pub fn session_ended(&mut self, session: SessionId) {
        self.names.remove(&session);
        self.afk.remove(&session);
        self.video_limits.remove(&session);
        self.password.take_if(|p| p.session == session);
        self.identity_ask.take_if(|a| a.session == session);
    }

    /// The name of `channel` in `session`, when its tree showed it.
    pub fn name_of(&self, session: SessionId, channel: ChannelId) -> Option<Arc<str>> {
        self.names.get(&session)?.get(&channel).cloned()
    }

    /// The channel whose password is asked for.
    pub fn password_ask(&self) -> Option<PasswordAsk> {
        self.password
    }

    /// Takes a refused join (`code` is `None` when no answer came).
    /// Returns whether the password dialog says it: it opens for a channel
    /// that wants a password, and answers the password it sent. Any other
    /// refusal ends the dialog.
    pub fn join_refused(
        &mut self,
        session: SessionId,
        channel: ChannelId,
        code: Option<WsErrorCode>,
    ) -> bool {
        let ask = self
            .password
            .filter(|p| (p.session, p.channel) == (session, channel));
        let (asked, sent) = (ask.is_some(), ask.is_some_and(|p| p.sent));
        let problem = match code {
            // The user closed the dialog before the answer came.
            Some(WsErrorCode::WrongPassword) if !asked => return true,
            Some(WsErrorCode::PasswordRequired) => None,
            Some(WsErrorCode::WrongPassword) => Some(PasswordProblem::Wrong),
            Some(WsErrorCode::RateLimited) if sent => Some(PasswordProblem::TooManyTries),
            None if sent => Some(PasswordProblem::NoAnswer),
            _ => {
                if sent {
                    self.password = None;
                }
                self.watch_next = None;
                return false;
            }
        };
        self.password = Some(PasswordAsk {
            session,
            channel,
            sent: false,
            problem,
        });
        true
    }

    /// The dialog sent a password, or could not (`sent` is false).
    pub fn password_sent(&mut self, sent: bool) {
        if let Some(ask) = &mut self.password {
            ask.sent = sent;
            ask.problem = (!sent).then_some(PasswordProblem::NoAnswer);
        }
    }

    /// The typed password cannot be the channel's: nothing was sent.
    pub fn password_impossible(&mut self) {
        if let Some(ask) = &mut self.password {
            ask.problem = Some(PasswordProblem::Wrong);
        }
    }

    /// The dialog is gone.
    pub fn password_closed(&mut self) {
        // Not when the join itself ended the dialog.
        if self.password.take().is_some() {
            self.watch_next = None;
        }
    }

    /// The session and channel of the call.
    pub fn place(&self) -> Option<(SessionId, ChannelId)> {
        call_channel(&self.status)
    }

    /// Everybody's identity in the call, when it is `session`'s.
    pub fn identity(&self, session: SessionId) -> CallIdentity {
        CallIdentity::of(&self.status, session)
    }

    /// The name of the call's channel, when its session's tree showed it.
    pub fn channel_name(&self) -> Option<Arc<str>> {
        let (session, channel) = call_channel(&self.status)?;
        self.name_of(session, channel)
    }

    /// Takes the client's call status at `now`. The timer starts when a
    /// join of another channel starts and runs through rejoins of the same
    /// channel (a server restart, a moved room), as the current client's
    /// `joinedAt`. Returns whether anything shown changed.
    pub fn set_status(&mut self, status: CallStatus, now: Instant) -> bool {
        match (call_channel(&status), self.since) {
            (None, _) => self.since = None,
            (Some(place), Some((s, c, _))) if place == (s, c) => {}
            (Some((s, c)), _) => self.since = Some((s, c, now)),
        }
        if status == self.status {
            return false;
        }
        match &status {
            CallStatus::Held { owner, media, .. } => self.pings.note(*owner, media),
            _ => self.pings.clear(),
        }
        // The password was right.
        if let CallStatus::Held { owner, .. } = &status {
            self.password
                .take_if(|p| (p.session, p.channel) == (owner.session_id, owner.channel));
        }
        self.status = status;
        true
    }

    /// Whether a click on voice channel `channel` of `session` joins it:
    /// not while the socket is down, and not when the user is in it or
    /// joining it already (the click would only restart the join).
    pub fn joins_on_click(&self, session: SessionId, channel: ChannelId, connected: bool) -> bool {
        connected && call_channel(&self.status) != Some((session, channel))
    }

    /// The voice panel at `now`; `None` while there is no call.
    pub fn panel(&self, now: Instant) -> Option<VoicePanel> {
        let (session, channel) = call_channel(&self.status)?;
        let elapsed = self.since.map_or(Duration::ZERO, |(_, _, at)| {
            now.saturating_duration_since(at)
        });
        let (phase, secured, ping_ms) = match &self.status {
            CallStatus::Held { media, .. } => {
                let phase = match &media.state {
                    None | Some(EngineState::Connecting) => match &media.error {
                        Some(e) => PanelPhase::Failed(failure(Some(e), media.was_connected)),
                        None => PanelPhase::Connecting,
                    },
                    Some(EngineState::Connected { secured: true }) => PanelPhase::Connected,
                    Some(EngineState::Connected { secured: false }) => PanelPhase::Securing,
                    Some(EngineState::Reconnecting) => PanelPhase::Reconnecting,
                    Some(_) => {
                        PanelPhase::Failed(failure(media.error.as_ref(), media.was_connected))
                    }
                };
                let secured = phase == PanelPhase::Connected;
                (phase, secured, media.rtt_ms.filter(|_| secured))
            }
            _ => (PanelPhase::Connecting, false, None),
        };
        Some(VoicePanel {
            session,
            channel,
            phase,
            secured,
            elapsed,
            ping_ms,
        })
    }

    /// The connection of the secured call, once measured.
    pub fn ping(&self) -> Option<CallPing> {
        let CallStatus::Held { media, .. } = &self.status else {
            return None;
        };
        if media.state != Some(EngineState::Connected { secured: true }) {
            return None;
        }
        let ms = media.rtt_ms.filter(|ms| *ms > 0)?;
        Some(CallPing {
            ms,
            quality: quality(media),
        })
    }

    /// The sound the server set for the held call's channel: its bit rate in
    /// bit/s and the server's name for it.
    pub fn sound(&self) -> Option<(u32, VoiceQuality)> {
        match &self.status {
            CallStatus::Held { media, .. } => media.sound,
            _ => None,
        }
    }

    /// The held call's connection in numbers; `None` while there is none.
    pub fn link(&self) -> Option<CallLink> {
        let CallStatus::Held { owner, media, .. } = &self.status else {
            return None;
        };
        Some(CallLink::new(owner.session_id, media, &self.pings))
    }

    /// Everyone who speaks in the held call when it is `session`'s, by user
    /// id: nobody unless the call is connected.
    pub fn speaking(&self, session: SessionId) -> Arc<[UserId]> {
        match &self.status {
            CallStatus::Held { owner, media, .. } if owner.session_id == session => {
                Arc::clone(&media.speaking)
            }
            _ => Arc::default(),
        }
    }
}

/// Who is in which voice channel of one session, in the order they
/// arrived, as the channel tree lists them (the current client keeps a
/// channel's participants in arrival order).
#[derive(Debug, Default)]
pub struct VoiceRoster {
    session: Option<SessionId>,
    rows: Arc<[VoiceStateRow]>,
    /// Per user: the channel they were last seen in and when they arrived
    /// there (a counter).
    arrived: HashMap<UserId, (ChannelId, u64)>,
    next: u64,
    resyncs: u64,
}

impl VoiceRoster {
    /// Nobody in voice.
    pub fn new() -> Self {
        Self::default()
    }

    /// The session the roster belongs to.
    pub fn session(&self) -> Option<SessionId> {
        self.session
    }

    /// Everyone in voice, by user id.
    pub fn rows(&self) -> &[VoiceStateRow] {
        &self.rows
    }

    /// Who is in `channel`, in the order they arrived.
    pub fn in_channel(&self, channel: ChannelId) -> Vec<UserId> {
        self.rows_in(channel).iter().map(|r| r.user_id).collect()
    }

    /// The server's row of `user`.
    pub fn row(&self, user: UserId) -> Option<&VoiceStateRow> {
        self.rows.iter().find(|r| r.user_id == user)
    }

    /// Takes the whole roster of `session`. A user new to a channel (a
    /// join, or a move from another) goes after those already in it; users
    /// that arrive together go by id.
    pub fn set(&mut self, session: SessionId, rows: Arc<[VoiceStateRow]>) {
        if self.session != Some(session) {
            *self = Self {
                session: Some(session),
                ..Self::default()
            };
        }
        self.arrived
            .retain(|u, (c, _)| rows.iter().any(|r| r.user_id == *u && r.channel_id == *c));
        let mut new: Vec<&VoiceStateRow> = rows
            .iter()
            .filter(|r| !self.arrived.contains_key(&r.user_id))
            .collect();
        new.sort_by_key(|r| r.user_id);
        for r in new {
            self.next += 1;
            self.arrived.insert(r.user_id, (r.channel_id, self.next));
        }
        self.rows = rows;
    }

    /// Notes how often the server sent the roster again as a whole.
    pub fn set_resyncs(&mut self, resyncs: u64) {
        self.resyncs = resyncs;
    }

    /// Everyone but `me` in `channel`, and how often the whole roster came
    /// again.
    pub fn others(&self, channel: ChannelId, me: Option<UserId>) -> (BTreeSet<UserId>, u64) {
        let others = self
            .rows
            .iter()
            .filter(|r| r.channel_id == channel && Some(r.user_id) != me)
            .map(|r| r.user_id)
            .collect();
        (others, self.resyncs)
    }

    /// Forgets `session`'s roster.
    pub fn session_ended(&mut self, session: SessionId) {
        if self.session == Some(session) {
            *self = Self::default();
        }
    }

    /// The rows of everybody in `channel`, in the order they arrived.
    pub fn rows_in(&self, channel: ChannelId) -> Vec<&VoiceStateRow> {
        let mut rows: Vec<&VoiceStateRow> = (self.rows.iter())
            .filter(|r| r.channel_id == channel)
            .collect();
        rows.sort_by_key(|r| self.arrived.get(&r.user_id).map_or(u64::MAX, |a| a.1));
        rows
    }

    /// The participants of each voice channel: their names from `name`
    /// (empty when the member is not known yet), the ring lit for everyone
    /// in `speaking`.
    pub fn participants(
        &self,
        name: impl Fn(UserId) -> Option<Arc<str>>,
        speaking: &[UserId],
    ) -> HashMap<ChannelId, Vec<VoiceParticipant>> {
        let mut rows: Vec<&VoiceStateRow> = self.rows.iter().collect();
        rows.sort_by_key(|r| self.arrived.get(&r.user_id).map_or(u64::MAX, |a| a.1));
        let mut out: HashMap<ChannelId, Vec<VoiceParticipant>> = HashMap::new();
        for r in rows {
            out.entry(r.channel_id).or_default().push(VoiceParticipant {
                user: r.user_id,
                name: name(r.user_id).unwrap_or_else(|| Arc::from("")),
                speaking: speaking.contains(&r.user_id),
                camera: r.camera,
                live: r.screenshare,
                music: false,
                heard: false,
                doing: None,
                silence: silence(r),
                shield: None,
            });
        }
        out
    }
}

/// The icon of `row`, with the rules of the current client's
/// `voiceRowModel.ts` (`audioModel`).
fn silence(row: &VoiceStateRow) -> Option<Silence> {
    let deafened = row.deafened || row.server_deafened;
    let by_moderator = if row.server_deafened {
        Some(ModeratorAct::Deafened)
    } else if row.server_muted {
        Some(ModeratorAct::Muted)
    } else {
        None
    };
    (deafened || row.muted || row.server_muted).then_some(Silence {
        deafened,
        by_moderator,
    })
}

#[cfg(test)]
mod tests {
    use owncord_client::types::{
        DisconnectReason, E2eeFailure, JoinAttempt, RequestId, VoiceOwner,
    };

    use super::*;

    fn ch(n: i64) -> ChannelId {
        ChannelId::new(n).unwrap()
    }

    fn uid(n: i64) -> UserId {
        UserId::new(n).unwrap()
    }

    fn sid() -> SessionId {
        SessionId::new(1).unwrap()
    }

    fn owner(channel: i64, attempt: u64) -> VoiceOwner {
        VoiceOwner {
            session_id: sid(),
            channel: ch(channel),
            join_attempt: JoinAttempt(attempt),
            request_id: RequestId::from_random_bytes([7; 16]),
        }
    }

    fn held(channel: i64, attempt: u64, media: CallMedia) -> CallStatus {
        CallStatus::Held {
            owner: owner(channel, attempt),
            media,
            moved: false,
        }
    }

    fn media(state: Option<EngineState>, error: Option<VoiceError>) -> CallMedia {
        CallMedia {
            state,
            error,
            ..CallMedia::default()
        }
    }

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

    #[test]
    fn the_panel_follows_the_engine() {
        let t0 = Instant::now();
        let mut call = VoiceCall::new();
        assert!(call.panel(t0).is_none(), "no call, no panel");

        call.set_status(
            CallStatus::Joining {
                session: sid(),
                channel: ch(10),
                moved: false,
                resumes: Default::default(),
            },
            t0,
        );
        let p = call.panel(t0).unwrap();
        assert_eq!(
            (p.phase, p.secured, p.channel),
            (PanelPhase::Connecting, false, ch(10))
        );

        let phase = |m: CallMedia| {
            let mut c = VoiceCall::new();
            c.set_status(held(10, 1, m), t0);
            let p = c.panel(t0).unwrap();
            (p.phase, p.secured, p.ping_ms)
        };
        assert_eq!(phase(media(None, None)).0, PanelPhase::Connecting);
        assert_eq!(
            phase(media(Some(EngineState::Connecting), None)).0,
            PanelPhase::Connecting
        );
        assert_eq!(
            phase(media(Some(EngineState::Connected { secured: false }), None)),
            (PanelPhase::Securing, false, None),
            "never secured before the engine says so"
        );
        let mut m = media(Some(EngineState::Connected { secured: true }), None);
        m.rtt_ms = Some(24);
        assert_eq!(phase(m), (PanelPhase::Connected, true, Some(24)));
        assert_eq!(
            phase(media(Some(EngineState::Reconnecting), None)).0,
            PanelPhase::Reconnecting
        );
        let lost = DisconnectReason::ConnectionLost;
        assert_eq!(
            phase(media(
                Some(EngineState::Disconnected(lost.clone())),
                Some(VoiceError::Connect)
            ))
            .0,
            PanelPhase::Failed(CallFailure::JoinFailed)
        );
        let mut m = media(
            Some(EngineState::Disconnected(lost.clone())),
            Some(VoiceError::Connect),
        );
        m.was_connected = true;
        assert_eq!(phase(m).0, PanelPhase::Failed(CallFailure::Lost));
        assert_eq!(
            phase(media(
                Some(EngineState::Disconnected(lost)),
                Some(VoiceError::E2ee(E2eeFailure::NoRoomKey))
            )),
            (PanelPhase::Failed(CallFailure::NotSecured), false, None)
        );
        assert_eq!(
            phase(media(
                Some(EngineState::Disconnected(DisconnectReason::RemovedByServer)),
                None
            ))
            .0,
            PanelPhase::Failed(CallFailure::Disconnected)
        );
    }

    #[test]
    fn the_timer_runs_from_the_join_through_rejoins_of_the_same_channel() {
        let t0 = Instant::now();
        let mut call = VoiceCall::new();
        call.set_status(
            CallStatus::Joining {
                session: sid(),
                channel: ch(10),
                moved: false,
                resumes: Default::default(),
            },
            t0,
        );
        let connected = media(Some(EngineState::Connected { secured: true }), None);
        call.set_status(held(10, 1, connected.clone()), t0 + Duration::from_secs(2));
        // A server restart: the call is joined again in the same channel.
        call.set_status(
            CallStatus::Joining {
                session: sid(),
                channel: ch(10),
                moved: false,
                resumes: Default::default(),
            },
            t0 + Duration::from_secs(60),
        );
        call.set_status(held(10, 2, connected.clone()), t0 + Duration::from_secs(61));
        let at = t0 + Duration::from_secs(90);
        assert_eq!(call.panel(at).unwrap().elapsed, Duration::from_secs(90));
        // Another channel starts the timer again.
        call.set_status(held(11, 3, connected), at);
        assert_eq!(
            call.panel(at + Duration::from_secs(5)).unwrap().elapsed,
            Duration::from_secs(5)
        );
    }

    #[test]
    fn the_same_channel_id_on_another_server_starts_the_timer_again() {
        let t0 = Instant::now();
        let mut call = VoiceCall::new();
        let connected = media(Some(EngineState::Connected { secured: true }), None);
        call.set_status(held(10, 1, connected.clone()), t0);
        let other = SessionId::new(2).unwrap();
        let at = t0 + Duration::from_secs(30);
        call.set_status(
            CallStatus::Joining {
                session: other,
                channel: ch(10),
                moved: false,
                resumes: Default::default(),
            },
            at,
        );
        assert_eq!(
            call.panel(at + Duration::from_secs(4)).unwrap().elapsed,
            Duration::from_secs(4)
        );
    }

    /// Edge case 2: the call moves to another device while the panel is
    /// open: the panel goes, the timer stops, and the user's mute and
    /// deafen stay for the next call.
    #[test]
    fn a_call_moved_elsewhere_closes_the_panel_and_keeps_the_controls() {
        let t0 = Instant::now();
        let mut call = VoiceCall::new();
        let _ = call.controls_mut().toggle_deafen(Moderation::default());
        call.set_status(
            held(
                10,
                1,
                media(Some(EngineState::Connected { secured: true }), None),
            ),
            t0,
        );
        assert!(call.panel(t0).is_some());
        assert!(call.set_status(CallStatus::Idle, t0 + Duration::from_secs(3)));
        assert!(call.panel(t0).is_none());
        assert!(call.controls().deafened() && call.controls().muted());
        // Joining again later starts a fresh timer.
        let later = t0 + Duration::from_secs(100);
        call.set_status(
            CallStatus::Joining {
                session: sid(),
                channel: ch(10),
                moved: false,
                resumes: Default::default(),
            },
            later,
        );
        assert_eq!(call.panel(later).unwrap().elapsed, Duration::ZERO);
    }

    #[test]
    fn an_undeafen_under_a_moderators_mute_leaves_no_mute_behind() {
        let free = Moderation::default();
        let muted = Moderation {
            muted: true,
            deafened: false,
        };
        let mut v = SelfVoice::default();
        let _ = v.toggle_deafen(free);
        assert_eq!(
            v.toggle_deafen(muted),
            [VoiceControl::Deafen(false), VoiceControl::Mute(false)]
        );
        assert!(!v.muted());
    }

    #[test]
    fn mute_and_deafen_follow_the_current_client() {
        let free = Moderation::default();
        let mut v = SelfVoice::default();
        // Deafen mutes too; undeafen unmutes again.
        assert_eq!(
            v.toggle_deafen(free),
            [VoiceControl::Deafen(true), VoiceControl::Mute(true)]
        );
        assert!(v.muted() && v.deafened());
        assert_eq!(
            v.toggle_deafen(free),
            [VoiceControl::Deafen(false), VoiceControl::Mute(false)]
        );
        assert!(!v.muted() && !v.deafened());
        // A mute from before the deafen stays after it.
        assert_eq!(v.toggle_mute(free), [VoiceControl::Mute(true)]);
        assert_eq!(v.toggle_deafen(free), [VoiceControl::Deafen(true)]);
        assert_eq!(v.toggle_deafen(free), [VoiceControl::Deafen(false)]);
        assert!(v.muted() && !v.deafened());
        // Unmuting while deafened undeafens too.
        assert_eq!(v.toggle_mute(free), [VoiceControl::Mute(false)]);
        let _ = v.toggle_deafen(free);
        assert_eq!(
            v.toggle_mute(free),
            [VoiceControl::Mute(false), VoiceControl::Deafen(false)]
        );
        // A moderator's mute or deafen is not the user's to lift.
        let modded = Moderation {
            muted: true,
            deafened: false,
        };
        assert!(v.toggle_mute(modded).is_empty());
        let _ = v.toggle_deafen(free);
        let deafened_by_mod = Moderation {
            muted: false,
            deafened: true,
        };
        assert!(v.toggle_deafen(deafened_by_mod).is_empty());
        assert_eq!(v.toggle_mute(deafened_by_mod), [VoiceControl::Mute(false)]);
        assert!(v.deafened(), "the moderator's deafen stays");
    }

    #[test]
    fn a_click_joins_unless_the_user_is_in_that_channel_already() {
        let t0 = Instant::now();
        let mut call = VoiceCall::new();
        assert!(call.joins_on_click(sid(), ch(10), true));
        assert!(!call.joins_on_click(sid(), ch(10), false), "socket down");
        call.set_status(
            CallStatus::Joining {
                session: sid(),
                channel: ch(10),
                moved: false,
                resumes: Default::default(),
            },
            t0,
        );
        assert!(!call.joins_on_click(sid(), ch(10), true), "a repeat click");
        call.set_status(held(10, 1, CallMedia::default()), t0);
        assert!(!call.joins_on_click(sid(), ch(10), true));
        assert!(call.joins_on_click(sid(), ch(11), true), "a switch");
        let other = SessionId::new(2).unwrap();
        assert!(call.joins_on_click(other, ch(10), true));
    }

    fn row(user: i64, channel: i64) -> VoiceStateRow {
        VoiceStateRow {
            channel_id: ch(channel),
            user_id: uid(user),
            muted: false,
            deafened: false,
            server_muted: false,
            server_deafened: false,
            camera: false,
            screenshare: false,
        }
    }

    fn listed(r: &VoiceRoster, channel: i64, speaking: &[UserId]) -> Vec<(i64, bool)> {
        let names = |u: UserId| (u.get() != 9).then(|| Arc::from(format!("u{}", u.get())));
        r.participants(names, speaking)
            .remove(&ch(channel))
            .unwrap_or_default()
            .into_iter()
            .map(|p| (p.user.get(), p.speaking))
            .collect()
    }

    #[test]
    fn participants_keep_their_arrival_order_and_show_who_speaks() {
        let mut r = VoiceRoster::new();
        r.set(sid(), Arc::from(vec![row(5, 10), row(2, 10)]));
        assert_eq!(
            listed(&r, 10, &[]),
            [(2, false), (5, false)],
            "together: by id"
        );
        r.set(sid(), Arc::from(vec![row(1, 10), row(2, 10), row(5, 10)]));
        assert_eq!(listed(&r, 10, &[]), [(2, false), (5, false), (1, false)]);
        // 2 moves to 11 and back: last in 10 now.
        r.set(sid(), Arc::from(vec![row(1, 10), row(2, 11), row(5, 10)]));
        assert_eq!(listed(&r, 11, &[]), [(2, false)]);
        r.set(sid(), Arc::from(vec![row(1, 10), row(2, 10), row(5, 10)]));
        assert_eq!(listed(&r, 10, &[]), [(5, false), (1, false), (2, false)]);
        // The rings: everyone who speaks.
        assert_eq!(
            listed(&r, 10, &[uid(1), uid(2)]),
            [(5, false), (1, true), (2, true)]
        );
        // An unknown member is listed with no name, the view names them.
        r.set(sid(), Arc::from(vec![row(9, 10)]));
        let p = r.participants(|_| None, &[]);
        assert_eq!(p[&ch(10)][0].name.as_ref(), "");
        // Another session starts over.
        let other = SessionId::new(2).unwrap();
        r.set(other, Arc::from(vec![row(3, 10)]));
        assert_eq!(r.session(), Some(other));
        r.session_ended(other);
        assert!(r.rows().is_empty());
    }

    /// The top bar's ping: only in a secured call with a measured round
    /// trip, as good as the worse of round trip and loss.
    #[test]
    fn the_ping_counts_the_worse_of_round_trip_and_loss() {
        let ping = |state, rtt_ms, loss_permille| {
            let mut call = VoiceCall::new();
            let media = CallMedia {
                rtt_ms,
                loss_permille,
                ..media(Some(state), None)
            };
            call.set_status(held(10, 1, media), Instant::now());
            call.ping().map(|p| (p.ms, p.quality))
        };
        let on = EngineState::Connected { secured: true };
        assert_eq!(ping(on.clone(), None, 0), None);
        assert_eq!(ping(EngineState::Reconnecting, Some(24), 0), None);
        for (ms, loss, quality) in [
            (24, 0, CallQuality::Good),
            (24, 10, CallQuality::Fair),
            (100, 0, CallQuality::Fair),
            (399, 20, CallQuality::Poor),
            (24, 100, CallQuality::Bad),
            (400, 0, CallQuality::Bad),
        ] {
            assert_eq!(ping(on.clone(), Some(ms), loss), Some((ms, quality)));
        }
        let shaky = CallMedia {
            jitter_ms: 50,
            ..CallMedia::default()
        };
        assert_eq!(quality(&shaky), CallQuality::Poor);
    }

    /// One icon per participant: a deafen wins over a mute, and what a
    /// moderator did wins over what the user did.
    #[test]
    fn a_participant_shows_one_mute_or_deafen_icon() {
        let shown = |muted, deafened, server_muted, server_deafened| {
            silence(&VoiceStateRow {
                muted,
                deafened,
                server_muted,
                server_deafened,
                ..row(1, 10)
            })
            .map(|s| (s.deafened, s.by_moderator))
        };
        assert_eq!(shown(false, false, false, false), None);
        assert_eq!(shown(true, false, false, false), Some((false, None)));
        assert_eq!(shown(true, true, false, false), Some((true, None)));
        assert_eq!(
            shown(true, false, true, false),
            Some((false, Some(ModeratorAct::Muted)))
        );
        assert_eq!(
            shown(true, true, true, false),
            Some((true, Some(ModeratorAct::Muted)))
        );
        assert_eq!(
            shown(true, true, true, true),
            Some((true, Some(ModeratorAct::Deafened)))
        );
    }

    /// Mute and deafen presses share a budget of two a second, as the
    /// current client: a third is dropped until the first is a second old.
    #[test]
    fn presses_keep_to_two_a_second() {
        let t0 = Instant::now();
        let mut call = VoiceCall::new();
        assert!(call.allow_toggle(t0));
        assert!(call.allow_toggle(t0 + Duration::from_millis(100)));
        assert!(!call.allow_toggle(t0 + Duration::from_millis(900)));
        assert!(call.allow_toggle(t0 + Duration::from_millis(1_000)));
        assert!(!call.allow_toggle(t0 + Duration::from_millis(1_050)));
        assert!(call.allow_toggle(t0 + Duration::from_millis(1_100)));
    }

    /// A failed join shows its line until the call goes idle; the next join
    /// starts a fresh timer.
    #[test]
    fn a_failed_join_closes_with_the_call() {
        let t0 = Instant::now();
        let mut call = VoiceCall::new();
        call.set_status(held(10, 1, media(None, Some(VoiceError::Connect))), t0);
        assert_eq!(
            call.panel(t0).map(|p| p.phase),
            Some(PanelPhase::Failed(CallFailure::JoinFailed))
        );
        assert!(call.set_status(CallStatus::Idle, t0 + Duration::from_secs(5)));
        assert_eq!(call.panel(t0), None);
        let t1 = t0 + Duration::from_secs(9);
        call.set_status(
            CallStatus::Joining {
                session: sid(),
                channel: ch(10),
                moved: false,
                resumes: Default::default(),
            },
            t1,
        );
        assert_eq!(call.panel(t1).map(|p| p.elapsed), Some(Duration::ZERO));
    }

    /// The microphone's states, the strongest first; nothing outside a call
    /// waits for a key.
    #[test]
    fn the_own_microphone_says_what_keeps_it_closed() {
        let t0 = Instant::now();
        let mut call = VoiceCall::new();
        assert!(call.set_talk(Talk::Closed));
        assert_eq!(call.own_mic(), OwnMic::Open, "no call");
        call.set_status(held(10, 1, CallMedia::default()), t0);
        assert_eq!(call.own_mic(), OwnMic::WaitsForKey);
        assert!(call.view().can_talk);
        assert!(call.set_talk(Talk::Open));
        assert_eq!(call.own_mic(), OwnMic::Open);
        let _ = call.controls_mut().toggle_mute(Moderation::default());
        assert_eq!(call.own_mic(), OwnMic::Muted);
        // Another server's channel 10 is not this one.
        let afk = || BTreeSet::from([ch(10)]);
        assert!(!call.set_afk_channels(SessionId::new(2).unwrap(), afk()));
        assert!(call.set_afk_channels(sid(), afk()));
        assert_eq!(call.own_mic(), OwnMic::AfkLocked);
        call.set_moderation(Moderation {
            muted: true,
            deafened: false,
        });
        assert_eq!(call.own_mic(), OwnMic::MutedByModerator);
        assert!(!call.view().can_talk);
    }

    /// The panel names the call's channel from its own session's channels,
    /// whichever session the tree shows now.
    #[test]
    fn the_call_keeps_its_channel_name_across_servers() {
        let t0 = Instant::now();
        let mut call = VoiceCall::new();
        let names = |n: &str| HashMap::from([(ch(10), Arc::from(n))]);
        call.set_status(held(10, 1, CallMedia::default()), t0);
        assert!(call.set_channel_names(sid(), names("Lounge")));
        // The tree moves to another server with its own channel 10.
        assert!(!call.set_channel_names(SessionId::new(2).unwrap(), names("Elsewhere")));
        assert_eq!(call.channel_name().as_deref(), Some("Lounge"));
        call.session_ended(sid());
        assert_eq!(call.channel_name(), None);
    }
}
