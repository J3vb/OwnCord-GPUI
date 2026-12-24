//! What a direct message call does outside its card and panel: the ring and
//! the ringback, the system's notice, and the toasts for a missed call, a
//! call nobody took and a voice room that is nearly full.
//!
//! The rules follow J3vb/OwnCord (AGPL-3.0)
//! `Client/src/features/direct-messages/callAlerts.ts` and
//! `outgoingCallFeedback.ts`, and `Client/src/lib/media/notificationSound.ts`:
//! a ring sounds even while the user is deafened, the ringback does not; Do
//! Not Disturb silences both and shows no notice, but the taskbar flashes.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use gpui::{App, BorrowAppContext as _, Entity, Global, Subscription, Task};
use owncord_client::notify::AlertView as _;
use owncord_client::platform::{NoticeTag, NoticeTarget, NoticeWords, Notifier};
use owncord_client::sounds::{AppSound, SoundSwitch};
use owncord_client::types::{
    CallEvent, ChannelId, IncomingCall, OutgoingCall, RingPhase, SessionId, VoiceRoomWarning,
};
use owncord_client::{SettingGroup, SettingsStore};
use owncord_ui::{Key, Text, Toast, ToastKind, UserText};
use owncord_viewmodel::{DmCallView, ViewModels, call_channel};

use crate::alerts::ModelView;
use crate::sounds;

/// How long the user reads how their call ended.
const OUTCOME_TIME: Duration = Duration::from_secs(6);
/// How long the warning about a nearly full room shows: it asks for a
/// decision.
const ROOM_WARNING_TIME: Duration = Duration::from_secs(15);

/// A sound that repeats until its call is over, or taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ring {
    /// Somebody calls the user.
    Incoming,
    /// The user's own call rings at the others.
    Outgoing,
}

impl Ring {
    fn switch(self) -> SoundSwitch {
        match self {
            Self::Incoming => SoundSwitch::Ring,
            Self::Outgoing => SoundSwitch::Ringback,
        }
    }
}

struct Rings {
    /// What repeats now, the burst that sounds, and the wait for the next.
    now: Option<(Ring, Option<u64>, Task<()>)>,
    /// The end tone of the user's own call.
    ended: Option<u64>,
    /// The user's own ring per session, as last seen.
    outgoing: HashMap<SessionId, OutgoingCall>,
}

impl Global for Rings {}

/// Rings for the calls of `models` while the returned subscription lives;
/// `sounds` plays them.
pub fn install(store: &SettingsStore, models: &Entity<ViewModels>, cx: &mut App) -> Subscription {
    cx.set_global(Rings {
        now: None,
        ended: None,
        outgoing: HashMap::new(),
    });
    let mut settings = store.subscribe(SettingGroup::Notifications);
    let weak = models.downgrade();
    cx.spawn(async move |cx| {
        while settings.changed().await.is_ok() {
            let Some(models) = weak.upgrade() else {
                return;
            };
            cx.update(|cx| ring(&models, cx));
        }
    })
    .detach();
    let calls = models.read(cx).calls.clone();
    let weak = models.downgrade();
    cx.observe(&calls, move |_, cx| {
        if let Some(models) = weak.upgrade() {
            // First, so the ringback is cut before the end tone.
            ring(&models, cx);
            outcomes(&models, cx);
        }
    })
}

/// What should ring now. A ring that is not heard leaves the ringback on.
fn wanted(models: &ViewModels, cx: &App) -> Option<Ring> {
    let calls = models.calls.read(cx);
    let loud = |session| !sounds::dnd_at(models, session, cx);
    let incoming = calls.rings().into_iter().any(|(s, _)| loud(s));
    let outgoing = calls
        .outgoing()
        .any(|(s, o)| matches!(o.phase, RingPhase::Ringing { .. }) && loud(s));
    [(incoming, Ring::Incoming), (outgoing, Ring::Outgoing)]
        .into_iter()
        .find(|(rings, r)| *rings && sounds::switched_on(r.switch(), cx))
        .map(|(_, r)| r)
}

/// Starts, changes or stops the ring to what the calls and settings say.
fn ring(models: &Entity<ViewModels>, cx: &mut App) {
    let wanted = wanted(models.read(cx), cx);
    let now = cx.global::<Rings>().now.as_ref().map(|(r, ..)| *r);
    if now == wanted {
        return;
    }
    if let Some((_, Some(sound), _)) = cx.global_mut::<Rings>().now.take() {
        sounds::stop(sound, cx);
    }
    if let Some(ring) = wanted {
        cut_end_tone(cx);
        burst(ring, models, cx);
    }
}

/// Sounds `ring` once and waits for the next time.
fn burst(ring: Ring, models: &Entity<ViewModels>, cx: &mut App) {
    let style = sounds::style(cx);
    let (sound, every) = match ring {
        Ring::Incoming => (AppSound::Ring, style.ring_every()),
        Ring::Outgoing => (AppSound::Ringback, style.ringback_every()),
    };
    // A deafened user hears a call, but not their own ring.
    let quiet = ring == Ring::Outgoing && sounds::deafened(models.read(cx), cx);
    let id = (!quiet)
        .then(|| sounds::play(sound, cx))
        .flatten()
        .map(|(id, _)| id);
    let weak = models.downgrade();
    let clock = cx.background_executor().clone();
    let next = cx.spawn(async move |cx| {
        clock.timer(every).await;
        let Some(models) = weak.upgrade() else {
            return;
        };
        cx.update(|cx| {
            // The task that runs this: dropped last.
            let _spent = cx.global_mut::<Rings>().now.take();
            ring_again(ring, &models, cx);
        });
    });
    cx.global_mut::<Rings>().now = Some((ring, id, next));
}

fn ring_again(last: Ring, models: &Entity<ViewModels>, cx: &mut App) {
    if wanted(models.read(cx), cx) == Some(last) {
        burst(last, models, cx);
    } else {
        ring(models, cx);
    }
}

fn cut_end_tone(cx: &mut App) {
    if let Some(sound) = cx.global_mut::<Rings>().ended.take() {
        sounds::stop(sound, cx);
    }
}

/// Says how the user's own calls ended that nobody took.
fn outcomes(models: &Entity<ViewModels>, cx: &mut App) {
    let m = models.read(cx);
    let now: HashMap<SessionId, OutgoingCall> = (m.calls.read(cx).outgoing())
        .map(|(s, o)| (s, o.clone()))
        .collect();
    let before = cx.update_global::<Rings, _>(|r, _| std::mem::replace(&mut r.outgoing, now));
    let over: Vec<(SessionId, OutgoingCall)> = (cx.global::<Rings>().outgoing.iter())
        .filter(|(s, o)| {
            let rang = before.get(s).is_none_or(|b| {
                b.channel != o.channel || matches!(b.phase, RingPhase::Ringing { .. })
            });
            rang && !matches!(o.phase, RingPhase::Ringing { .. })
        })
        .map(|(s, o)| (*s, o.clone()))
        .collect();
    for (session, call) in over {
        end_tone(models, session, cx);
        // The call panel says it where it is on screen.
        if !on_screen(models.read(cx), session, call.channel, cx)
            && let Some(text) = outcome_text(models.read(cx), session, &call, cx)
        {
            Toast::new(ToastKind::Info, text)
                .lasting(OUTCOME_TIME)
                .show(cx);
        }
    }
}

/// The tone after the ringback, unless a call rings over it.
fn end_tone(models: &Entity<ViewModels>, session: SessionId, cx: &mut App) {
    let m = models.read(cx);
    if cx.global::<Rings>().now.is_some()
        || sounds::dnd_at(m, session, cx)
        || sounds::deafened(m, cx)
        || !sounds::switched_on(SoundSwitch::Ringback, cx)
    {
        return;
    }
    cut_end_tone(cx);
    let id = sounds::play(AppSound::CallEnded, cx).map(|(id, _)| id);
    cx.global_mut::<Rings>().ended = id;
}

fn outcome_text(m: &ViewModels, session: SessionId, call: &OutgoingCall, cx: &App) -> Option<Text> {
    let key = match call.phase {
        RingPhase::Ringing { .. } => return None,
        RingPhase::Declined => Key::CallDeclinedShort,
        RingPhase::Offline => Key::CallPeerOffline,
        RingPhase::NoAnswer => return Some(Text::new(Key::CallNoAnswerShort)),
    };
    Some(Text::new(key).arg("name", dm_name(m, session, call.channel, cx)?))
}

/// The DM's name, for a text.
fn dm_name(
    m: &ViewModels,
    session: SessionId,
    dm: ChannelId,
    cx: &App,
) -> Option<gpui::SharedString> {
    let dm = m.direct.read(cx).entry(session, dm)?;
    Some(UserText::new(dm.title.to_string()).0)
}

/// Whether the DM's conversation is what the user looks at.
fn on_screen(m: &ViewModels, session: SessionId, dm: ChannelId, cx: &App) -> bool {
    let nav = m.navigator.read(cx);
    nav.session() == Some(session)
        && nav.settings().is_none()
        && (nav.main_channel_shown() == Some(dm) || nav.open_dm() == Some(dm))
}

/// Says that the server refused to ring in `dm`: the other person has not
/// accepted the user's message request. The open conversation says it above
/// its composer.
pub fn needs_acceptance(
    models: &Entity<ViewModels>,
    session: SessionId,
    dm: ChannelId,
    cx: &mut App,
) {
    let m = models.read(cx);
    let group = (m.direct.read(cx).entry(session, dm)).is_some_and(|e| e.row.is_group);
    if !group && on_screen(m, session, dm, cx) {
        return;
    }
    let name = dm_name(models.read(cx), session, dm, cx)
        .unwrap_or_else(|| Text::new(Key::CallOtherPerson).resolve());
    Toast::new(
        ToastKind::Error,
        Text::new(Key::CallNeedsAcceptance).arg("name", name),
    )
    .show(cx);
}

/// The user's ring in `dm` did not go out. The panel of the call says it to
/// a user who is alone there. Says it in a toast with `say`, unless that
/// panel is on screen, the user left the call, or a 1:1 is up already.
pub fn not_rung(
    models: &Entity<ViewModels>,
    session: SessionId,
    dm: ChannelId,
    say: bool,
    cx: &mut App,
) {
    let m = models.read(cx);
    if call_channel(m.voice.read(cx).status()) != Some((session, dm)) {
        return;
    }
    let group = (m.direct.read(cx).entry(session, dm)).is_some_and(|e| e.row.is_group);
    let up = matches!(m.dm_call(session, dm, cx),
        DmCallView::Connected { others, .. } if !others.is_empty());
    if !up {
        let calls = m.calls.clone();
        calls.update(cx, |c, cx| {
            c.set_failed(session, dm);
            cx.notify();
        });
    }
    let quiet = if up {
        !group
    } else {
        on_screen(models.read(cx), session, dm, cx)
    };
    if say && !quiet {
        Toast::new(ToastKind::Error, Text::new(Key::CallNotRung)).show(cx);
    }
}

/// The notices of calls that ring, one per session.
#[derive(Debug, Default)]
pub(crate) struct CallNotices {
    shown: HashMap<SessionId, NoticeTag>,
    /// Calls whose event came before the state that shows them.
    early: HashMap<SessionId, IncomingCall>,
}

impl CallNotices {
    /// Takes the notices down of calls that no longer ring, however they
    /// ended.
    pub(crate) fn withdraw_ended(
        &mut self,
        notifier: &dyn Notifier,
        models: &ViewModels,
        cx: &App,
    ) {
        let calls = models.calls.read(cx);
        self.shown.retain(|session, tag| {
            let rings = calls
                .of(*session)
                .and_then(|c| c.incoming.as_ref())
                .is_some_and(|c| c.channel == tag.channel);
            if !rings {
                notifier.withdraw(tag);
            }
            rings
        });
    }

    /// The early calls that ring by now, to tell of them. Forgets those
    /// that would be over.
    pub(crate) fn arrived(
        &mut self,
        models: &ViewModels,
        now: Instant,
        cx: &App,
    ) -> Vec<(SessionId, IncomingCall)> {
        let calls = models.calls.read(cx);
        let rings = |session: &SessionId, call: &mut IncomingCall| {
            (calls.of(*session).and_then(|c| c.incoming.as_ref()))
                .is_some_and(|c| c.channel == call.channel)
        };
        self.early.retain(|_, call| call.until > now);
        self.early.extract_if(rings).collect()
    }

    /// Tells the user of `event`, as far as the call's card does not.
    pub(crate) fn on_event(
        &mut self,
        event: &CallEvent,
        view: &ModelView<'_>,
        words: &NoticeWords,
        notifier: &dyn Notifier,
    ) -> Told {
        let away = !view.window_focused();
        let popup = away && !view.dnd() && view.prefs().desktop_notifications;
        let session = view.session();
        // A newer call takes the place of an early one, and an end ends it.
        let (CallEvent::Ringing(c) | CallEvent::Missed(c) | CallEvent::Replaced(c)) = event;
        let ringing = matches!(event, CallEvent::Ringing(_));
        (self.early).retain(|s, e| *s != session || !ringing && e.channel != c.channel);
        match event {
            CallEvent::Ringing(call) => {
                // Over already, or the state that shows it still comes.
                if !view.rings(call.channel) {
                    self.early.insert(session, call.clone());
                    return Told::default();
                }
                if popup {
                    let notice = notice(call, false, view, words);
                    self.shown.insert(session, notice.tag.clone());
                    notifier.show(notice);
                }
                // Also under Do Not Disturb: it is all the user would see.
                Told {
                    flash: away && view.prefs().flash_taskbar,
                    toast: None,
                }
            }
            CallEvent::Missed(call) => {
                if popup {
                    notifier.show(notice(call, true, view, words));
                }
                Told {
                    flash: false,
                    toast: Some(on_server(missed(call, view), view)),
                }
            }
            // The newer call's notice is the one to act on.
            CallEvent::Replaced(call) => Told {
                flash: false,
                toast: Some(on_server(
                    match view.group_name(call.channel) {
                        Some(name) => {
                            Text::new(Key::CallMissedGroup).arg("name", UserText::new(name).0)
                        }
                        None => missed(call, view),
                    },
                    view,
                )),
            },
        }
    }
}

/// What is left to do for a call event.
#[derive(Debug, Default)]
pub(crate) struct Told {
    /// Ask for attention.
    pub flash: bool,
    /// Say this.
    pub toast: Option<Text>,
}

impl Told {
    pub(crate) fn deliver(self, cx: &mut App) {
        if self.flash {
            crate::platform::flash(cx);
        }
        if let Some(text) = self.toast {
            Toast::new(ToastKind::Info, text).show(cx);
        }
    }
}

/// The caller as everything else names them; the handle for somebody the
/// member list does not know.
fn caller(call: &IncomingCall, view: &ModelView<'_>) -> String {
    (view.user_name(call.from)).unwrap_or_else(|| call.username.to_string())
}

fn missed(call: &IncomingCall, view: &ModelView<'_>) -> Text {
    Text::new(Key::NoticeMissedCall).arg("name", UserText::new(caller(call, view)).0)
}

/// `text` with the server's name, once the user is signed in to more than one.
fn on_server(text: Text, view: &ModelView<'_>) -> Text {
    match view.server_label() {
        Some(server) => Text::new(Key::CallOnServer)
            .arg("text", text.resolve())
            .arg("server", UserText::new(server).0),
        None => text,
    }
}

fn notice(
    call: &IncomingCall,
    missed: bool,
    view: &ModelView<'_>,
    words: &NoticeWords,
) -> owncord_client::platform::Notice {
    let target = NoticeTarget {
        session: view.session(),
        server: view.server_key(),
        channel: call.channel,
        message: None,
    };
    words.call(
        &caller(call, view),
        missed,
        view.server_label().as_deref(),
        view.streamer_mode(),
        target,
    )
}

/// Warns an administrator that a voice room is nearly full, or larger than
/// what was tested.
pub(crate) fn room_warning(
    session: SessionId,
    warning: &VoiceRoomWarning,
    models: &Entity<ViewModels>,
    cx: &mut App,
) {
    let name = models
        .read(cx)
        .voice
        .read(cx)
        .name_of(session, warning.channel_id)
        .map_or_else(
            || Text::new(Key::VoiceRoomUnnamed).resolve(),
            |n| UserText::new(n.to_string()).0,
        );
    let (key, bound, count) = if warning.limit > 0 {
        (Key::VoiceRoomNearLimit, "limit", warning.limit)
    } else {
        (Key::VoiceRoomNoLimit, "measured", warning.measured)
    };
    let text = Text::new(key)
        .arg("name", name)
        .arg("users", warning.users.to_string())
        .arg(bound, count.to_string());
    Toast::new(ToastKind::Warning, text)
        .lasting(ROOM_WARNING_TIME)
        .show(cx);
}
