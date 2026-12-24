//! The call of a DM, between its header and its messages (UI-63): who is in
//! it, the call's buttons, and what to do when it rings or nobody came. The
//! main pane's panel can be dragged taller and folded to one row; the DM
//! popup always shows the row.
//!
//! A DM call is presence in the DM's voice channel, so this draws what the
//! view models already hold ([`DmCallView`]). After J3vb/OwnCord (AGPL-3.0)
//! `Client/src/features/direct-messages/DmCallPanel.ts` and `dm-call/`.

use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Context, DispatchPhase, Entity, FocusHandle, FontWeight, Hsla,
    InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, ParentElement as _, Pixels, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Task, WeakEntity, Window, canvas,
    div, px,
};
use owncord_client::types::{
    CameraState, ChannelId, ScreenShareState, SessionId, SoundShareState, UserId,
};
use owncord_services::{Spot, avatar_picture};
use owncord_ui::Avatar;
use owncord_ui::kit::{IconName, icon, tooltip};
use owncord_ui::play_on_hover;
use owncord_ui::{Button, ButtonKind, Key, Text, Theme, UserText};
use owncord_viewmodel::{
    ConnectionBadge, DmCallView, PanelPhase, Shield, Unanswered, ViewModels, call_channel,
    format_call_timer,
};

use super::chrome::{VoiceButton, VoiceButtons};
use super::identity::shield_mark;
use super::shell::ServerShell;
use super::voice::{phase_text, secured_chip, tone_color};
use crate::ChatActions;

/// The panel's height before it was dragged.
const DEFAULT_H: f32 = 224.;
/// The least height that shows the avatars and the buttons, and what the two
/// lines between them add.
const LEAST_H: f32 = 200.;
const CAPTION_H: f32 = 48.;
/// What the panel leaves to the header, the composer and a few messages.
const CHAT_H: f32 = 250.;
/// An arrow key on the handle.
const STEP: f32 = 24.;
/// How many people get a big avatar.
const BIG: usize = 4;

/// Where a panel is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallPlace {
    /// Above the main pane's messages.
    Main,
    /// In the DM popup, as one row.
    Popup,
}

/// Where somebody is while the call shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Presence {
    Here,
    /// It rings at them, or they ring here.
    Ringing,
    /// A member of the group who is not in the call.
    Absent,
}

/// Somebody the panel draws.
#[derive(Clone, PartialEq)]
struct Person {
    id: UserId,
    /// `None` for the user.
    name: Option<SharedString>,
    avatar: SharedString,
    /// Their picture's path.
    picture: Option<Arc<str>>,
    presence: Presence,
    speaking: bool,
    muted: bool,
    deafened: bool,
    shield: Option<Shield>,
}

impl Person {
    fn label(&self) -> SharedString {
        (self.name.clone()).unwrap_or_else(|| Text::new(Key::CallYou).resolve())
    }
}

/// All a panel draws apart from the timer, to redraw only on a change.
#[derive(Clone, PartialEq)]
struct Shown {
    session: SessionId,
    dm: ChannelId,
    title: SharedString,
    view: DmCallView,
    people: Vec<Person>,
    /// The call's own state, while the user is in it.
    phase: Option<PanelPhase>,
    secured: bool,
    /// When somebody else first came.
    since: Option<Instant>,
    buttons: VoiceButtons,
    /// The user's camera is on, or starting.
    camera: bool,
    /// The user's screen is shared, or that starts.
    sharing: bool,
    /// The user shares music.
    music: bool,
    connected: bool,
    /// The name of the call that joining this one leaves.
    leaves: Option<SharedString>,
}

/// The panel; draws nothing while the DM has no call.
pub struct CallPanel {
    models: Entity<ViewModels>,
    chat: Rc<dyn ChatActions>,
    shell: WeakEntity<ServerShell>,
    place: CallPlace,
    shown: Option<Shown>,
    folded: bool,
    /// The height the user dragged it to.
    height: Option<f32>,
    /// The pointer's and the panel's height where a drag began.
    drag: Option<(Pixels, f32)>,
    handle: FocusHandle,
    tick: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl CallPanel {
    /// The panel of `place`; mute and deafen go through `shell`.
    pub fn new(
        models: Entity<ViewModels>,
        chat: Rc<dyn ChatActions>,
        shell: WeakEntity<ServerShell>,
        place: CallPlace,
        cx: &mut Context<Self>,
    ) -> Self {
        let m = models.read(cx);
        let (calls, servers, voice) = (m.calls.clone(), m.servers.clone(), m.voice.clone());
        let (direct, members, navigator) = (
            m.direct.clone(),
            m.shown_members().clone(),
            m.navigator.clone(),
        );
        let subs = vec![
            cx.observe(&calls, |this: &mut Self, _, cx| this.follow(cx)),
            cx.observe(&servers, |this, _, cx| this.follow(cx)),
            cx.observe(&voice, |this, _, cx| this.follow(cx)),
            cx.observe(&direct, |this, _, cx| this.follow(cx)),
            cx.observe(&members, |this, _, cx| this.follow(cx)),
            cx.observe(&navigator, |this, _, cx| this.follow(cx)),
        ];
        let mut this = Self {
            models,
            chat,
            shell,
            place,
            shown: None,
            folded: false,
            height: None,
            drag: None,
            handle: cx.focus_handle().tab_stop(true),
            tick: None,
            _subscriptions: subs,
        };
        this.follow(cx);
        this
    }

    fn follow(&mut self, cx: &mut Context<Self>) {
        let now = shown(self.models.read(cx), self.place, cx);
        if now != self.shown {
            if now.as_ref().map(|s| s.dm) != self.shown.as_ref().map(|s| s.dm) {
                self.drag = None;
            }
            self.shown = now;
            cx.notify();
        }
    }

    /// Draws again when the timer's second changes.
    fn schedule(&mut self, elapsed: Option<Duration>, cx: &mut Context<Self>) {
        self.tick = elapsed.map(|elapsed| {
            let into = Duration::from_nanos(u64::from(elapsed.subsec_nanos()));
            let wait = Duration::from_secs(1).saturating_sub(into);
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(wait).await;
                this.update(cx, |_, cx| cx.notify()).ok();
            })
        });
    }

    fn drag_to(&mut self, y: Pixels, down: bool, cx: &mut Context<Self>) {
        let Some((from, start)) = self.drag else {
            return;
        };
        if down {
            self.height = Some(start + f32::from(y - from));
        } else {
            // The button came up outside the window.
            self.drag = None;
        }
        cx.notify();
    }

    /// Up and Down move the handle, Home puts the panel's own height back.
    fn handle_key(&mut self, ev: &KeyDownEvent, drawn: f32, cx: &mut Context<Self>) {
        if ev.keystroke.modifiers.modified() {
            return;
        }
        self.height = match ev.keystroke.key.as_str() {
            "up" => Some(drawn - STEP),
            "down" => Some(drawn + STEP),
            "home" => None,
            _ => return,
        };
        cx.stop_propagation();
        cx.notify();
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

fn shown(m: &ViewModels, place: CallPlace, cx: &App) -> Option<Shown> {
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
    // Who is there, and who is wanted.
    let (here, ringing): (Vec<UserId>, Vec<UserId>) = match &view {
        DmCallView::None => return None,
        DmCallView::Incoming(ring) => (Vec::new(), vec![ring.from]),
        DmCallView::Live { in_room, .. } => (in_room.clone(), Vec::new()),
        DmCallView::Outgoing { pending, .. } => (vec![me], pending.to_vec()),
        DmCallView::Unanswered(_) => (vec![me], Vec::new()),
        DmCallView::Connected { others, .. } => {
            let mut here = others.clone();
            here.push(me);
            (here, Vec::new())
        }
    };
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
    let people = (ringing.into_iter().map(|u| (u, Presence::Ringing)))
        .chain(here.into_iter().map(|u| (u, Presence::Here)))
        .chain(absent.into_iter().map(|u| (u, Presence::Absent)))
        .map(|(u, p)| person(u, p))
        .collect();
    let mine = call_channel(voice.status()) == Some((session, dm));
    let panel = voice.panel(Instant::now()).filter(|_| mine);
    let leaves = match &view {
        DmCallView::Live {
            leaves: Some((s, channel)),
            ..
        } => Some(
            (direct.entry(*s, *channel).map(|e| Arc::clone(&e.title)))
                .or_else(|| voice.channel_name())
                .map(|n| UserText::new(n.to_string()).0)
                .unwrap_or_default(),
        ),
        _ => None,
    };
    let answered = m.calls.read(cx).of(session).and_then(|c| c.answered);
    Some(Shown {
        session,
        dm,
        title: SharedString::from(entry.title.to_string()),
        people,
        phase: panel.as_ref().map(|p| p.phase),
        secured: panel.is_some_and(|p| p.secured),
        since: answered
            .filter(|a| mine && a.channel == dm)
            .map(|a| a.since),
        buttons: super::chrome::voice_buttons(voice),
        camera: voice.camera() != CameraState::Off,
        sharing: voice.screen() != ScreenShareState::Off,
        music: voice.music() != SoundShareState::Off,
        connected: (server.entry(session)).is_some_and(|e| e.badge == ConnectionBadge::Connected),
        leaves,
        view,
    })
}

/// Whether a panel on screen shows the call of the DM `channel`: it answers
/// a ring there, so no card does.
pub(super) fn panel_shows(
    m: &ViewModels,
    session: SessionId,
    channel: ChannelId,
    window: &Window,
    cx: &App,
) -> bool {
    let nav = m.navigator.read(cx);
    if nav.session() != Some(session) || nav.settings().is_some() {
        return false;
    }
    let popup = nav.open_dm() == Some(channel) && !super::direct::DirectDock::narrow(window);
    (popup || nav.main_channel_shown() == Some(channel))
        && m.direct.read(cx).is_dm(session, channel)
}

/// What a line about the call says, and its colour.
fn status(s: &Shown, cx: &App) -> Option<(SharedString, Hsla)> {
    let c = Theme::of(cx).colors;
    let named = |key| Text::new(key).arg("name", s.title.clone()).resolve();
    if let Some(phase) = s.phase
        && phase != PanelPhase::Connected
    {
        let (key, tone) = phase_text(phase);
        return Some((Text::new(key).resolve(), tone_color(tone, cx)));
    }
    Some(match &s.view {
        DmCallView::Outgoing { .. } => (Text::new(Key::CallCallingShort).resolve(), c.text_warning),
        DmCallView::Unanswered(why) => (
            match why {
                Unanswered::Declined => named(Key::CallDeclinedShort),
                Unanswered::NoAnswer => Text::new(Key::CallNoAnswerShort).resolve(),
                Unanswered::Offline => named(Key::CallPeerOffline),
                Unanswered::NotRung => Text::new(Key::CallNotRung).resolve(),
            },
            c.text_danger,
        ),
        DmCallView::Connected {
            peer_left: true, ..
        } => (named(Key::CallPeerLeft), c.text_muted),
        _ => return None,
    })
}

/// The two lines under the avatars, when somebody has to come or did not.
fn caption(s: &Shown) -> Option<[SharedString; 2]> {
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

/// The Call button of a DM's header: calls, or joins a call that runs. It is
/// green and does nothing while the user is in the call.
pub(super) fn call_header_button(
    id: &'static str,
    models: &Entity<ViewModels>,
    chat: &Rc<dyn ChatActions>,
    (session, dm): (SessionId, ChannelId),
    cx: &App,
) -> AnyElement {
    let m = models.read(cx);
    let view = m.dm_call(session, dm, cx);
    let (label, look, start) = match view {
        DmCallView::None => (Key::CallStart, Look::Bare, true),
        DmCallView::Live { .. } => (Key::CallJoin, Look::Bare, false),
        DmCallView::Incoming(_) => (Key::CallAcceptLong, Look::Bare, false),
        _ => (Key::CallRunning, Look::Running, false),
    };
    let ready = super::call_card::may_join(m, session, dm, cx);
    let label = Text::new(label).resolve();
    let label = match super::dm_waiting::waits_for(m, session, dm, cx).filter(|_| start) {
        Some(name) => Text::new(Key::DmWaitingCall)
            .arg("action", label)
            .arg("name", name)
            .resolve(),
        None => label,
    };
    let look = if ready || look == Look::Running {
        look
    } else {
        Look::Off
    };
    let (models, chat) = (models.clone(), Rc::clone(chat));
    call_button(id, IconName::Phone, label, look, 32., cx)
        .when(look == Look::Bare, |d| {
            d.on_click(move |_, _, cx| {
                if !super::call_card::may_join(models.read(cx), session, dm, cx) {
                    return;
                }
                if start {
                    chat.start_call(session, dm, cx);
                } else {
                    chat.answer_call(session, dm, cx);
                }
            })
        })
        .into_any_element()
}

/// How a round button of the call looks.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Look {
    /// No fill until hovered.
    Bare,
    /// The user is in this call.
    Running,
    Plain,
    /// Mute or deafen is on.
    On,
    /// The camera is on.
    Lit,
    Accept,
    Leave,
    Off,
}

fn call_button(
    id: &'static str,
    glyph: IconName,
    label: SharedString,
    look: Look,
    size: f32,
    cx: &App,
) -> gpui::Stateful<gpui::Div> {
    let t = Theme::of(cx);
    let c = t.colors;
    let (bg, hover, text) = match look {
        Look::Bare => (gpui::transparent_black(), c.bg_hover, c.interactive_normal),
        Look::Running => (c.bg_active, c.bg_active, c.text_positive),
        Look::Plain | Look::Off => (c.bg_input, c.bg_hover, c.text_normal),
        Look::Lit => (c.accent, c.accent_hover, c.on_accent),
        Look::On => (c.bg_input, c.bg_hover, c.text_danger),
        Look::Accept => (c.success_fill, c.success_fill_hover(), c.on_fill),
        Look::Leave => (c.danger_fill, c.danger_fill_hover, c.on_fill),
    };
    owncord_ui::pressable(div().id(id), cx)
        // Where a press does nothing Tab goes on, but one that was just
        // pressed keeps the keyboard.
        .tab_stop(!matches!(look, Look::Off | Look::Running))
        .debug_selector(move || id.into())
        .flex_none()
        .size(px(size))
        .flex()
        .items_center()
        .justify_center()
        .rounded(t.radius.md)
        .bg(bg)
        .text_color(text)
        .tooltip(tooltip(label))
        .map(|d| match look {
            Look::Off => d.opacity(0.4),
            Look::Running => d,
            _ => d.cursor_pointer().hover(move |s| s.bg(hover)),
        })
        .child(icon(glyph).size(px(size * 0.46)))
}

/// An avatar with its ring and its mute or deafen mark, `surface` behind it.
/// Their shield is at the top right.
fn face(
    p: &Person,
    size: f32,
    surface: Hsla,
    (shell, session): (&WeakEntity<ServerShell>, SessionId),
    cx: &App,
) -> AnyElement {
    let t = Theme::of(cx);
    let c = t.colors;
    let mark = if p.deafened {
        Some(IconName::HeadphoneOff)
    } else {
        p.muted.then_some(IconName::MicOff)
    };
    let picture = p
        .picture
        .as_deref()
        .and_then(|a| avatar_picture(session, a, Spot("call-face", p.id.get())));
    let mut avatar = Avatar::new(p.avatar.clone(), px(size)).picture(picture.clone());
    if p.speaking || p.presence == Presence::Ringing {
        avatar = avatar.ring(c.green);
    }
    let (id, badge) = (p.id.get(), (size * 0.32).max(12.));
    play_on_hover(div().id(("call-face", id.unsigned_abs())), &picture)
        .debug_selector(move || format!("call-face-{id}"))
        .relative()
        .flex_none()
        .when(p.presence == Presence::Absent, |d| {
            d.opacity(0.4)
                .tooltip(tooltip(Text::new(Key::CallNotIn).resolve()))
        })
        .when(p.presence == Presence::Ringing, |d| d.opacity(0.7))
        .child(avatar)
        .children(mark.map(|glyph| {
            div()
                .absolute()
                .right(px(-2.))
                .bottom(px(-2.))
                .size(px(badge))
                .rounded_full()
                .bg(surface)
                .flex()
                .items_center()
                .justify_center()
                .text_color(c.text_danger)
                .child(icon(glyph).size(px(badge * 0.7)))
        }))
        .children(p.shield.as_ref().map(|s| {
            let side = badge * 0.7;
            div()
                .absolute()
                .right(px(-2.))
                .top(px(-2.))
                .size(px(badge))
                .rounded_full()
                .bg(surface)
                .flex()
                .items_center()
                .justify_center()
                .child(shield_mark(shell, session, p.id, s, side, cx))
        }))
        .into_any_element()
}

impl CallPanel {
    /// Mute, deafen, camera, screen and leave.
    fn controls(&self, s: &Shown, size: f32, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let toggle = |id, b: VoiceButton, cx: &App| {
            let look = match (b.disabled, b.icon) {
                (true, _) => Look::Off,
                (false, IconName::MicOff | IconName::HeadphoneOff) => Look::On,
                _ => Look::Plain,
            };
            call_button(id, b.icon, Text::new(b.label).resolve(), look, size, cx)
        };
        let (mic, deafen) = (s.buttons.mic, s.buttons.deafen);
        let mut out = vec![
            toggle("call-mute", mic, cx)
                .when(!mic.disabled, |d| {
                    d.on_click(cx.listener(|this, _, _, cx| {
                        this.shell.update(cx, |s, cx| s.toggle_mute(cx)).ok();
                    }))
                })
                .into_any_element(),
            toggle("call-deafen", deafen, cx)
                .when(!deafen.disabled, |d| {
                    d.on_click(cx.listener(|this, _, _, cx| {
                        this.shell.update(cx, |s, cx| s.toggle_deafen(cx)).ok();
                    }))
                })
                .into_any_element(),
        ];
        let camera = self.shell.upgrade().and_then(|s| s.read(cx).camera_press());
        if let Some(press) = camera {
            let (label, look) = if s.camera {
                (Key::CallCameraOff, Look::Lit)
            } else {
                (Key::CallCameraOn, Look::Plain)
            };
            let label = Text::new(label).resolve();
            out.push(
                call_button("call-camera", IconName::Video, label, look, size, cx)
                    .on_click(move |_, window, cx| press(window, cx))
                    .into_any_element(),
            );
        }
        let screen = self.shell.upgrade().and_then(|s| s.read(cx).screen_press());
        if let Some(press) = screen {
            let (label, look) = if s.sharing {
                (Key::ShareButtonOn, Look::Lit)
            } else {
                (Key::ShareButton, Look::Plain)
            };
            let label = Text::new(label).resolve();
            out.push(
                call_button("call-screen", IconName::Monitor, label, look, size, cx)
                    .on_click(move |_, window, cx| press(window, cx))
                    .into_any_element(),
            );
        }
        let music = self.shell.upgrade().and_then(|s| s.read(cx).music_press());
        if let Some(press) = music {
            let (label, look) = if s.music {
                (Key::MusicStop, Look::Lit)
            } else {
                (Key::MusicShare, Look::Plain)
            };
            let label = Text::new(label).resolve();
            out.push(
                call_button("call-music", IconName::Music, label, look, size, cx)
                    .on_click(move |_, window, cx| press(window, cx))
                    .into_any_element(),
            );
        }
        let label = Text::new(Key::CallLeave).resolve();
        out.push(
            call_button(
                "call-leave",
                IconName::PhoneOff,
                label,
                Look::Leave,
                size,
                cx,
            )
            .on_click(cx.listener(|this, _, _, cx| {
                if let Some(s) = &this.shown {
                    this.chat.leave_voice(s.session, cx);
                }
            }))
            .into_any_element(),
        );
        out
    }

    /// Accept and decline.
    fn answers(&self, s: &Shown, size: f32, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let accept = Text::new(Key::CallAcceptLong).resolve();
        let look = if s.connected { Look::Accept } else { Look::Off };
        vec![
            call_button("call-accept", IconName::Phone, accept, look, size, cx)
                .when(s.connected, |d| {
                    d.on_click(cx.listener(|this, _, _, cx| this.join(cx)))
                })
                .into_any_element(),
            call_button(
                "call-decline",
                IconName::PhoneOff,
                Text::new(Key::CallDeclineLong).resolve(),
                Look::Leave,
                size,
                cx,
            )
            .on_click(cx.listener(|this, _, _, cx| {
                if let Some(s) = &this.shown {
                    this.chat.decline_call(s.session, s.dm, cx);
                }
            }))
            .into_any_element(),
        ]
    }

    fn join(&self, cx: &mut App) {
        if let Some(s) = &self.shown
            && super::call_card::may_join(self.models.read(cx), s.session, s.dm, cx)
        {
            self.chat.answer_call(s.session, s.dm, cx);
        }
    }

    /// A button with words: Join, Ring again.
    fn wide(
        id: &'static str,
        label: Key,
        glyph: Option<IconName>,
        ready: bool,
        f: impl Fn(&Self, &mut App) + 'static,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let me = cx.entity().downgrade();
        let mut b = Button::new(id, ButtonKind::Primary, Text::new(label)).disabled(!ready);
        if let Some(glyph) = glyph {
            b = b.leading_icon(glyph);
        }
        div()
            .debug_selector(move || id.into())
            .flex_none()
            .child(b.on_click(move |_, cx| {
                me.update(cx, |this, cx| f(this, cx)).ok();
            }))
            .into_any_element()
    }

    fn ring_again(s: &Shown, cx: &mut Context<Self>) -> AnyElement {
        Self::wide(
            "call-ring-again",
            Key::CallRingAgain,
            None,
            s.connected,
            |this, cx| {
                if let Some(s) = &this.shown {
                    this.chat.ring_call(s.session, s.dm, cx);
                }
            },
            cx,
        )
    }

    /// The call as one row.
    fn row(&self, s: &Shown, timer: Option<SharedString>, cx: &mut Context<Self>) -> gpui::Div {
        let t = *Theme::of(cx);
        let c = t.colors;
        let live = matches!(s.view, DmCallView::Live { .. });
        let (title, sub) = match &s.view {
            DmCallView::Incoming(_) => caption(s).map(|[a, b]| (a, Some(b))).unwrap_or_default(),
            DmCallView::Live { in_room, .. } => {
                let who = match (in_room.len(), s.people.first()) {
                    (1, Some(p)) => Text::new(Key::CallLiveOne).arg("name", p.label()),
                    (n, _) => Text::new(Key::CallLiveMany).arg("count", n.to_string()),
                };
                let hint = s.leaves.clone().map_or_else(
                    || Text::new(Key::CallJoinHint),
                    |leaves| Text::new(Key::CallSwitchHint).arg("channel", leaves),
                );
                (who.resolve(), Some(hint.resolve()))
            }
            _ => {
                let speaker = (s.people.iter())
                    .find(|p| p.speaking && p.name.is_some())
                    .map(|p| {
                        Text::new(Key::CallSpeaking)
                            .arg("name", p.label())
                            .resolve()
                    });
                let line = status(s, cx).map(|(text, _)| text);
                let title = match (line, timer) {
                    (Some(line), Some(timer)) => SharedString::from(format!("{line} · {timer}")),
                    (Some(text), None) | (None, Some(text)) => text,
                    (None, None) => Text::new(Key::VoiceConnected).resolve(),
                };
                (title, speaker)
            }
        };
        let mut tail = match &s.view {
            DmCallView::Incoming(_) => self.answers(s, 32., cx),
            DmCallView::Live { .. } => {
                let label = if s.leaves.is_some() {
                    Key::CallSwitch
                } else {
                    Key::CallJoin
                };
                vec![Self::wide(
                    "call-join",
                    label,
                    Some(IconName::Phone),
                    s.connected,
                    Self::join,
                    cx,
                )]
            }
            _ => self.controls(s, 32., cx),
        };
        let again = matches!(
            s.view,
            DmCallView::Unanswered(_)
                | DmCallView::Connected {
                    can_ring_again: true,
                    ..
                }
        );
        if again {
            tail.insert(0, Self::ring_again(s, cx));
        }
        div()
            .debug_selector(|| "call-row".into())
            .flex_none()
            .w_full()
            .px(t.space.s3)
            .py(t.space.s2)
            .flex()
            .items_center()
            .gap(t.space.s2)
            // The popup has no room for more faces.
            .children(
                (s.people.iter())
                    .take(if self.place == CallPlace::Popup { 2 } else { 6 })
                    .filter(|p| live || self.place == CallPlace::Main || p.name.is_some())
                    .map(|p| face(p, 28., c.bg_tertiary, (&self.shell, s.session), cx)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .debug_selector(|| "call-row-title".into())
                            .truncate()
                            .text_size(t.text.sm)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(c.header_primary)
                            .child(title),
                    )
                    .children(sub.map(|sub| {
                        div()
                            .truncate()
                            .text_size(t.text.xs)
                            .text_color(c.text_muted)
                            .child(sub)
                    })),
            )
            .children(tail)
    }

    fn fold_button(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (glyph, label) = if self.folded {
            (IconName::ChevronDown, Key::CallUnfold)
        } else {
            (IconName::ChevronUp, Key::CallFold)
        };
        let me = cx.entity().downgrade();
        div()
            .flex_none()
            .debug_selector(|| "call-fold".into())
            .child(
                Button::icon("call-fold", glyph, Text::new(label))
                    .small()
                    .on_click(move |_, cx| {
                        me.update(cx, |this, cx| {
                            this.folded = !this.folded;
                            cx.notify();
                        })
                        .ok();
                    }),
            )
    }

    /// The timer and what is wrong, over the avatars.
    fn top(
        &self,
        s: &Shown,
        timer: Option<SharedString>,
        folds: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let t = *Theme::of(cx);
        let c = t.colors;
        div()
            .flex_none()
            .h(px(32.))
            .w_full()
            .pl(t.space.s4)
            .pr(t.space.s2)
            .flex()
            .items_center()
            .gap(t.space.s2)
            .text_size(t.text.sm)
            .children(timer.map(|timer| {
                div()
                    .debug_selector(|| "call-timer".into())
                    .text_color(c.header_primary)
                    .child(timer)
            }))
            .when(s.secured, |d| d.child(secured_chip("call-secured", cx)))
            .children(status(s, cx).map(|(text, color)| {
                div()
                    .debug_selector(|| "call-status".into())
                    .min_w_0()
                    .truncate()
                    .text_color(color)
                    .child(text)
            }))
            .child(div().flex_1())
            .when(folds, |d| d.child(self.fold_button(cx)))
    }

    fn stage(s: &Shown, shell: &WeakEntity<ServerShell>, cx: &App) -> gpui::Div {
        let t = *Theme::of(cx);
        let c = t.colors;
        let size = if s.people.len() > BIG { 48. } else { 72. };
        div()
            .debug_selector(|| "call-stage".into())
            .flex_1()
            .min_h_0()
            .w_full()
            .px(t.space.s4)
            .flex()
            .flex_wrap()
            .items_center()
            .content_center()
            .justify_center()
            .gap(px(12.))
            .overflow_hidden()
            .children(s.people.iter().map(|p| {
                div()
                    .w(px(size + 52.))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(6.))
                    .child(face(p, size, c.bg_tertiary, (shell, s.session), cx))
                    .child(
                        div()
                            .max_w_full()
                            .truncate()
                            .text_size(t.text.sm)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(c.header_primary)
                            .child(p.label()),
                    )
            }))
    }

    /// The bottom edge, to drag, and the listeners that follow the pointer
    /// meanwhile.
    fn resizer(&self, drawn: f32, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let c = Theme::of(cx).colors;
        let focused = self.handle.is_focused(window);
        let grip = div()
            .id("call-resize")
            .debug_selector(|| "call-resize".into())
            .track_focus(&self.handle)
            .flex_none()
            .w_full()
            .h(px(12.))
            .flex()
            .items_center()
            .justify_center()
            .cursor_ns_resize()
            .tooltip(tooltip(Text::new(Key::CallResize).resolve()))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    if ev.click_count == 2 {
                        this.height = None;
                    } else {
                        this.drag = Some((ev.position.y, drawn));
                    }
                    cx.notify();
                }),
            )
            .on_key_down(cx.listener(move |this, ev, _, cx| this.handle_key(ev, drawn, cx)))
            .child(div().w(px(44.)).h(px(4.)).rounded_full().bg(if focused {
                c.accent
            } else {
                c.border_strong
            }));
        let mut out = vec![grip.into_any_element()];
        if self.drag.is_some() {
            let me = cx.entity().downgrade();
            out.push(
                canvas(
                    |_, _, _| {},
                    move |_, (), window, _| {
                        let (moving, ending) = (me.clone(), me.clone());
                        window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                            if phase == DispatchPhase::Capture {
                                let down = ev.pressed_button == Some(MouseButton::Left);
                                (moving.update(cx, |p, cx| p.drag_to(ev.position.y, down, cx)))
                                    .ok();
                            }
                        });
                        window.on_mouse_event(move |ev: &MouseUpEvent, phase, _, cx| {
                            if phase == DispatchPhase::Capture {
                                (ending.update(cx, |p, cx| p.drag_to(ev.position.y, false, cx)))
                                    .ok();
                            }
                        });
                    },
                )
                .absolute()
                .size_0()
                .into_any_element(),
            );
        }
        out
    }
}

impl Render for CallPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(s) = self.shown.clone() else {
            self.tick = None;
            return div().into_any_element();
        };
        let t = *Theme::of(cx);
        let c = t.colors;
        let now = cx.background_executor().now();
        let elapsed = s.since.map(|since| now.saturating_duration_since(since));
        self.schedule(elapsed, cx);
        let timer = elapsed.map(|e| SharedString::from(format_call_timer(e)));
        let caption = caption(&s);
        let least = LEAST_H + if caption.is_some() { CAPTION_H } else { 0. };
        let bars = t.layout.top_bar_height + t.layout.bottom_bar_height;
        let room = f32::from(window.viewport_size().height - bars) - CHAT_H;
        let folds = matches!(
            s.view,
            DmCallView::Outgoing { .. } | DmCallView::Connected { .. }
        );
        let frame = div()
            // The buttons of another DM's panel are others.
            .id(SharedString::from(format!(
                "call-panel-{:?}-{}",
                s.session, s.dm
            )))
            .debug_selector(|| "call-panel".into())
            .relative()
            .flex_none()
            .w_full()
            .flex()
            .flex_col()
            .items_center()
            .bg(c.bg_tertiary)
            .border_b_1()
            .border_color(c.border);
        let row = self.place == CallPlace::Popup
            || matches!(s.view, DmCallView::Live { .. })
            || (folds && self.folded)
            || room < least;
        if row {
            let unfolds = self.place == CallPlace::Main && folds && room >= least;
            let row = self.row(&s, timer, cx);
            return frame
                .child(row.when(unfolds, |d| d.child(self.fold_button(cx))))
                .into_any_element();
        }
        let height = self.height.unwrap_or(DEFAULT_H).max(least).min(room);
        let buttons = match &s.view {
            DmCallView::Incoming(_) => self.answers(&s, 38., cx),
            DmCallView::Unanswered(_) => {
                let mut b = vec![Self::ring_again(&s, cx)];
                b.extend(self.controls(&s, 38., cx).pop());
                b
            }
            DmCallView::Connected {
                can_ring_again: true,
                ..
            } => {
                let mut b = vec![Self::ring_again(&s, cx)];
                b.extend(self.controls(&s, 38., cx));
                b
            }
            _ => self.controls(&s, 38., cx),
        };
        frame
            .h(px(height))
            .child(self.top(&s, timer, folds, cx))
            .child(Self::stage(&s, &self.shell, cx))
            .children(caption.map(|[title, sub]| {
                div()
                    .debug_selector(|| "call-caption".into())
                    .flex_none()
                    .max_w_full()
                    .px(t.space.s4)
                    .flex()
                    .flex_col()
                    .items_center()
                    .child(
                        div()
                            .text_size(t.text.md)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(c.header_primary)
                            .child(title),
                    )
                    .child(
                        div()
                            .text_size(t.text.xs)
                            .text_color(c.text_muted)
                            .child(sub),
                    )
            }))
            .child(
                div()
                    .flex_none()
                    .pt(t.space.s2)
                    .pb(t.space.s1)
                    .flex()
                    .items_center()
                    .gap(t.space.s2)
                    .children(buttons),
            )
            .children(self.resizer(height, window, cx))
            .into_any_element()
    }
}
