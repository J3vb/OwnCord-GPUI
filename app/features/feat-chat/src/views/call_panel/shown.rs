//! What a panel of a DM's call draws, as the view models have it, and the
//! words about it.

use std::sync::Arc;
use std::time::Instant;

use gpui::{App, Hsla, SharedString};
use owncord_client::types::{CameraState, ChannelId, ScreenShareState, SessionId, UserId};
use owncord_ui::voice::call_name;
use owncord_ui::{Key, Text, Theme, UserText};
use owncord_viewmodel::{
    CallExtra, ConnectionBadge, DmCallView, DmPane, PanelPhase, Shield, Unanswered, ViewModels,
    WhyOff, call_channel,
};

use super::CallPlace;
use crate::views::chrome::{VoiceButtons, voice_buttons};
use crate::views::voice::{PhaseTone, phase_line, tone_color};

/// Where somebody is while the call shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Presence {
    Here,
    /// It rings at them, or they ring here.
    Ringing,
    /// A member of the group who is not in the call.
    Absent,
}

/// Somebody the panel draws.
#[derive(Clone, PartialEq)]
pub(super) struct Person {
    pub(super) id: UserId,
    /// `None` for the user.
    pub(super) name: Option<SharedString>,
    pub(super) avatar: SharedString,
    /// Their picture's path.
    pub(super) picture: Option<Arc<str>>,
    pub(super) presence: Presence,
    pub(super) speaking: bool,
    pub(super) muted: bool,
    pub(super) deafened: bool,
    pub(super) shield: Option<Shield>,
}

impl Person {
    /// They are not in the call.
    pub(super) fn wanted(&self) -> bool {
        self.presence != Presence::Here
    }

    pub(super) fn label(&self) -> SharedString {
        (self.name.clone()).unwrap_or_else(|| Text::new(Key::CallYou).resolve())
    }
}

/// All a panel draws apart from the timer, to redraw only on a change.
#[derive(Clone, PartialEq)]
pub(super) struct Shown {
    pub(super) session: SessionId,
    pub(super) dm: ChannelId,
    pub(super) title: SharedString,
    pub(super) view: DmCallView,
    pub(super) people: Vec<Person>,
    /// The call's own state, while the user is in it.
    pub(super) phase: Option<PanelPhase>,
    /// What it says about that, and its colour.
    pub(super) state: Option<(SharedString, PhaseTone)>,
    pub(super) secured: bool,
    /// How many people's sound does not decrypt.
    pub(super) not_decrypted: usize,
    /// When somebody else first came.
    pub(super) since: Option<Instant>,
    pub(super) buttons: VoiceButtons,
    /// The user's camera is on, or starting.
    pub(super) camera: bool,
    /// The user's screen is shared, or that starts.
    pub(super) sharing: bool,
    /// Why the buttons for the camera and the screen are off.
    pub(super) why_off: [Option<WhyOff>; 2],
    /// The call's tiles show in this panel.
    pub(super) tiles: bool,
    /// The user folded the panel.
    pub(super) folded: bool,
    pub(super) connected: bool,
    /// The name of the call that joining this one leaves.
    pub(super) leaves: Option<SharedString>,
}

impl Shown {
    /// The connection itself has something to say, before the call does.
    pub(super) fn has_trouble(&self) -> bool {
        self.phase.is_some_and(|p| p != PanelPhase::Connected)
    }

    pub(super) fn speaker(&self) -> Option<&Person> {
        (self.people.iter()).find(|p| p.speaking && p.name.is_some())
    }
}

/// `user`'s name in the DM `peers`, else in the member list.
fn name_of(m: &ViewModels, shown: SessionId, dm: ChannelId, user: UserId, cx: &App) -> Arc<str> {
    let direct = m.direct.read(cx);
    let peer = (direct.entry(shown, dm)).and_then(|e| e.row.peers.iter().find(|p| p.id == user));
    if let Some(p) = peer {
        return Arc::clone(if p.display_name.is_empty() {
            &p.username
        } else {
            &p.display_name
        });
    }
    let members = m.shown_members().read(cx);
    (members.members().iter())
        .filter(|_| members.session() == Some(shown))
        .find(|x| x.user == user)
        .map_or_else(|| Arc::from(""), |x| Arc::clone(&x.name))
}

/// Who is in the call, the user `me` first, and who is wanted.
fn in_it(view: &DmCallView, me: UserId) -> Option<(Vec<UserId>, Vec<UserId>)> {
    Some(match view {
        DmCallView::None => return None,
        DmCallView::Incoming(ring) => (Vec::new(), vec![ring.from]),
        DmCallView::Live { in_room, .. } => (in_room.clone(), Vec::new()),
        DmCallView::Outgoing { pending, .. } => (vec![me], pending.to_vec()),
        DmCallView::Unanswered(_) => (vec![me], Vec::new()),
        DmCallView::Connected { others, .. } => {
            let here = std::iter::once(me).chain(others.iter().copied());
            (here.collect(), Vec::new())
        }
    })
}

pub(super) fn shown(m: &ViewModels, place: CallPlace, cx: &App) -> Option<Shown> {
    let nav = m.navigator.read(cx);
    let session = nav.session()?;
    let dm = match place {
        CallPlace::Main => nav.main_channel(),
        CallPlace::Popup => nav.open_dm(),
    }?;
    let direct = m.direct.read(cx);
    let entry = direct.entry(session, dm)?;
    let view = m.dm_call(session, dm, cx);
    let server = m.servers.read(cx);
    let me = server.user(session)?;
    let everyone = || entry.row.peers.iter().map(|p| p.id);
    let (here, ringing) = in_it(&view, me)?;
    let rings_here = matches!(view, DmCallView::Incoming(_));
    let absent: Vec<UserId> = everyone()
        .filter(|_| entry.row.is_group && !rings_here)
        .filter(|u| !here.contains(u) && !ringing.contains(u))
        .collect();
    let voice = m.voice.read(cx);
    let (speaking, own, moderation) = (
        voice.speaking(session),
        voice.controls(),
        voice.moderation(),
    );
    let identity = voice.identity(session);
    let person = |id: UserId, presence: Presence| {
        let row = m.voice_row(session, id);
        let mine = id == me;
        let muted = if mine {
            own.muted() || moderation.muted
        } else {
            row.is_some_and(|r| r.muted || r.server_muted)
        };
        let deafened = if mine {
            own.deafened() || moderation.deafened
        } else {
            row.is_some_and(|r| r.deafened || r.server_deafened)
        };
        let here = presence == Presence::Here;
        let name = if mine {
            server
                .entry(session)
                .and_then(|e| m.own_name(e, cx))
                .unwrap_or_default()
        } else {
            name_of(m, session, dm, id, cx)
        };
        let name = UserText::new(name.to_string()).0;
        Person {
            id,
            name: (!mine).then(|| name.clone()),
            avatar: name,
            picture: m.avatar_of(session, id, cx),
            presence,
            speaking: here && !muted && speaking.contains(&id),
            muted: here && muted,
            deafened: here && deafened,
            shield: (here && identity.channel() == Some(dm))
                .then(|| identity.shield(id, Some(me)))
                .flatten(),
        }
    };
    let people = (here.into_iter().map(|u| (u, Presence::Here)))
        .chain(ringing.into_iter().map(|u| (u, Presence::Ringing)))
        .chain(absent.into_iter().map(|u| (u, Presence::Absent)))
        .map(|(u, p)| person(u, p))
        .collect();
    let mine = call_channel(voice.status()) == Some((session, dm));
    let panel = voice.panel(Instant::now()).filter(|_| mine);
    let leaves = match &view {
        DmCallView::Live {
            leaves: Some(_), ..
        } => Some(call_name(voice)),
        _ => None,
    };
    let answered = m.calls.read(cx).of(session).and_then(|c| c.answered);
    Some(Shown {
        session,
        dm,
        title: SharedString::from(entry.title.to_string()),
        people,
        phase: panel.as_ref().map(|p| p.phase),
        state: panel.as_ref().map(|p| phase_line(p.phase, session, m, cx)),
        secured: panel.is_some_and(|p| p.secured),
        not_decrypted: panel.map_or(0, |p| p.not_decrypted),
        since: answered
            .filter(|a| mine && a.channel == dm)
            .map(|a| a.since),
        buttons: voice_buttons(voice),
        camera: voice.camera() != CameraState::Off,
        sharing: voice.screen() != ScreenShareState::Off,
        why_off: [CallExtra::Camera, CallExtra::Screen].map(|what| voice.why_off(what)),
        tiles: mine
            && m.dm_tiles(cx)
                == Some(match place {
                    CallPlace::Main => DmPane::Main,
                    CallPlace::Popup => DmPane::Popup,
                }),
        folded: place == CallPlace::Main && m.call_grid.read(cx).folded(),
        connected: (server.entry(session)).is_some_and(|e| e.badge == ConnectionBadge::Connected),
        leaves,
        view,
    })
}

/// What the panel says about the call, and its colour. `left` is whether it
/// says that the other person left.
pub(super) fn status(s: &Shown, left: bool, cx: &App) -> (SharedString, Hsla) {
    let c = Theme::of(cx).colors;
    let named = |key| Text::new(key).arg("name", s.title.clone()).resolve();
    let plain = |key| Text::new(key).resolve();
    let connected = || {
        let (text, tone) = (s.state.clone())
            .unwrap_or_else(|| (Text::new(Key::VoiceConnected).resolve(), PhaseTone::Good));
        (text, tone_color(tone, cx))
    };
    if s.has_trouble() {
        return connected();
    }
    match &s.view {
        DmCallView::Incoming(_) => (plain(Key::CallCardIncoming), c.text_warning),
        DmCallView::Live { in_room, .. } => {
            let who = match (in_room.len(), s.people.first()) {
                (1, Some(p)) => Text::new(Key::CallLiveOne).arg("name", p.label()),
                (n, _) => Text::new(Key::CallLiveMany).arg("count", n.to_string()),
            };
            (who.resolve(), c.text_positive)
        }
        DmCallView::Outgoing { .. } => (plain(Key::CallCallingShort), c.text_warning),
        DmCallView::Unanswered(why) => (
            match why {
                Unanswered::Declined => named(Key::CallDeclinedShort),
                Unanswered::NoAnswer => plain(Key::CallNoAnswerShort),
                Unanswered::Offline => named(Key::CallPeerOffline),
                Unanswered::NotRung => plain(Key::CallNotRung),
            },
            c.text_danger,
        ),
        DmCallView::Connected {
            peer_left: true, ..
        } if left => (named(Key::CallPeerLeft), c.text_positive),
        _ => connected(),
    }
}

/// The two lines under the avatars, when somebody has to come or did not.
pub(super) fn caption(s: &Shown) -> Option<[SharedString; 2]> {
    let named = |key| Text::new(key).arg("name", s.title.clone()).resolve();
    match &s.view {
        DmCallView::Incoming(_) => {
            let caller = s.people.first().map(Person::label).unwrap_or_default();
            Some([
                Text::new(Key::CallIsCalling).arg("name", caller).resolve(),
                Text::new(Key::CallVoiceCall).resolve(),
            ])
        }
        DmCallView::Outgoing { .. } => Some([
            named(Key::CallCalling),
            Text::new(Key::CallRingingHint).resolve(),
        ]),
        DmCallView::Unanswered(why) => Some([
            named(match why {
                Unanswered::Declined => Key::CallDeclined,
                Unanswered::NoAnswer => Key::CallNoAnswer,
                Unanswered::Offline => Key::CallPeerOffline,
                Unanswered::NotRung => Key::CallNotRung,
            }),
            named(Key::CallStillIn),
        ]),
        _ => None,
    }
}
