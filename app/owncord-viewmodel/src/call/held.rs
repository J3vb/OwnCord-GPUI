//! The call the user is in (D-27, UI-11): its status, devices and timer, and
//! the password a locked channel asks for.
//!
//! A click on the channel the user is in does not join again, as in J3vb/OwnCord
//! (AGPL-3.0) `Client/src/features/channels/voiceChannelClick.ts`.

mod identity_ask;
mod key_review;
mod last_place;
mod own_mic;
mod sharing;
mod watch_next;
mod why_off;

pub use identity_ask::{IdentityAsk, JoinBy};
pub use key_review::KeyReview;
pub use own_mic::OwnMic;
pub use why_off::{CallExtra, WhyOff};

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

use owncord_client::types::{
    CallStatus, CameraState, ChannelId, EngineState, ScreenShareState, SessionId, SharedSound,
    SoundShareState, UserId, VoiceQuality, VoiceWatching, WsErrorCode,
};

use super::controls::{Moderation, SelfVoice, TOGGLE_WINDOW, TOGGLES_PER_WINDOW, Talk};
use super::panel::{CallPing, PanelPhase, VoicePanel, failure, quality};
use crate::call::chimes::{CallHeard, Others};
use crate::call::dm_calls::call_channel;
use crate::call::identity::CallIdentity;
use crate::call::link::{CallLink, Pings};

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

/// The call as the panel and the user bar show it.
#[derive(Debug, Default)]
pub struct VoiceCall {
    status: CallStatus,
    /// The session and channel the timer runs for, and since when.
    since: Option<(SessionId, ChannelId, Instant)>,
    /// Where the call before this one was, and when it ended.
    ended: Option<(SessionId, ChannelId, Instant)>,
    controls: SelfVoice,
    /// A moderator's mute or deafen of the user in the call.
    moderation: Moderation,
    /// Everyone else in the call's channel, and how often the server sent
    /// that session's roster again as a whole.
    others: Others,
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
    /// A key the user wants to look at, until its dialog is up.
    key_review: Option<KeyReview>,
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

    /// The user's own camera in the held call, or in the lost one that is
    /// joined again.
    pub fn camera(&self) -> CameraState {
        match &self.status {
            CallStatus::Held { media, .. } => media.camera,
            CallStatus::Joining { resumes, .. } if resumes.camera => CameraState::Starting,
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

    /// Whether the user is deafened in a call, by themselves or by a moderator.
    pub fn deafened_in_call(&self) -> bool {
        let on = self.controls.deafened() || self.moderation().deafened;
        on && self.status != CallStatus::Idle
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
    pub fn set_others(&mut self, others: Others) -> bool {
        if self.others == others {
            return false;
        }
        self.others = others;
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

    /// The call as its sounds follow it.
    pub fn view(&self) -> CallHeard {
        CallHeard {
            place: self.place(),
            moved: matches!(
                self.status,
                CallStatus::Joining { moved: true, .. } | CallStatus::Held { moved: true, .. }
            ),
            connected: matches!(&self.status, CallStatus::Held { media, .. }
                if matches!(media.state, Some(EngineState::Connected { .. }))),
            others: self.others.clone(),
            sharing: Arc::clone(&self.sharing),
            viewers: self.viewers(),
            muted: self.controls.muted(),
            deafened: self.controls.deafened(),
            moderation: self.moderation,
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

    /// Takes the names of `session`'s voice channels and conversations.
    /// Returns whether the call's name changed.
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
        self.key_review.take_if(|r| r.session == session);
    }

    /// The name of `channel` in `session`, when that showed it.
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

    /// The dialog is gone. Returns the session and channel of the join that
    /// the user takes back with it: its password was sent and not answered.
    pub fn password_closed(&mut self) -> Option<(SessionId, ChannelId)> {
        // `None` when the join itself ended the dialog.
        let ask = self.password.take()?;
        self.watch_next = None;
        ask.sent.then_some((ask.session, ask.channel))
    }

    /// The session and channel of the call.
    pub fn place(&self) -> Option<(SessionId, ChannelId)> {
        call_channel(&self.status)
    }

    /// Everybody's identity in the call, when it is `session`'s.
    pub fn identity(&self, session: SessionId) -> CallIdentity {
        CallIdentity::of(&self.status, session)
    }

    /// The name of the call's channel or conversation, when its session
    /// showed it. For words on the screen: `owncord_ui::call_name`.
    pub fn channel_name(&self) -> Option<Arc<str>> {
        let (session, channel) = self.place()?;
        self.name_of(session, channel)
    }

    /// Takes the client's call status at `now`. The timer starts when a
    /// join of another channel starts and runs through rejoins of the same
    /// channel (a server restart, a moved room), as the current client's
    /// `joinedAt`. Returns whether anything shown changed.
    pub fn set_status(&mut self, status: CallStatus, now: Instant) -> bool {
        self.moved_to(call_channel(&status), now);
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
        connected && self.place() != Some((session, channel))
    }

    /// The voice panel at `now`; `None` while there is no call.
    pub fn panel(&self, now: Instant) -> Option<VoicePanel> {
        let (session, channel) = self.place()?;
        let elapsed = self.since.map_or(Duration::ZERO, |(_, _, at)| {
            now.saturating_duration_since(at)
        });
        let (phase, secured, ping_ms, not_decrypted) = match &self.status {
            CallStatus::Held { media, .. } => {
                let phase = match &media.state {
                    None | Some(EngineState::Connecting) => match &media.error {
                        Some(e) => PanelPhase::Failed(failure(Some(e), media.was_connected)),
                        None => media
                            .waits_for
                            .map_or(PanelPhase::Connecting, PanelPhase::Waiting),
                    },
                    Some(EngineState::Connected { secured: true }) => PanelPhase::Connected,
                    Some(EngineState::Connected { secured: false }) => PanelPhase::Securing,
                    Some(EngineState::Reconnecting) => PanelPhase::Reconnecting,
                    Some(_) => {
                        PanelPhase::Failed(failure(media.error.as_ref(), media.was_connected))
                    }
                };
                let secured = phase == PanelPhase::Connected;
                let ping_ms = media.rtt_ms.filter(|_| secured);
                (phase, secured, ping_ms, media.not_decrypted.len())
            }
            _ => (PanelPhase::Connecting, false, None, 0),
        };
        Some(VoicePanel {
            session,
            channel,
            phase,
            secured,
            not_decrypted,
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::call::controls::Moderation;
    use crate::call::panel::{CallFailure, CallQuality};
    use owncord_client::types::{
        CallMedia, DisconnectReason, E2eeFailure, JoinAttempt, RequestId, VoiceError, VoiceOwner,
    };

    fn ch(n: i64) -> ChannelId {
        ChannelId::new(n).unwrap()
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

    /// Deafened outside a call, the user hears the app's sounds.
    #[test]
    fn deafened_counts_in_a_call_only() {
        let mut call = VoiceCall::new();
        call.controls_mut().toggle_deafen(Moderation::default());
        assert!(!call.deafened_in_call());
        call.set_status(held(10, 1, media(None, None)), Instant::now());
        assert!(call.deafened_in_call());
        call.controls_mut().toggle_deafen(Moderation::default());
        assert!(!call.deafened_in_call());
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
