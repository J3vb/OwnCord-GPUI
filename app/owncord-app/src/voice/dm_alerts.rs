//! What a direct message call does outside its card and panel: the ring, the
//! ringback and the tone at the end, and the toasts for a call nobody took
//! and a ring that was refused. The system's notices are in `alerts`.
//!
//! The rules follow J3vb/OwnCord (AGPL-3.0)
//! `Client/src/features/direct-messages/callAlerts.ts` and
//! `outgoingCallFeedback.ts`, and `Client/src/lib/media/notificationSound.ts`:
//! a ring sounds even while the user is deafened, the ringback does not; Do
//! Not Disturb silences both.

use std::collections::HashMap;
use std::time::Duration;

use gpui::{App, BorrowAppContext as _, Entity, Global, Subscription, Task};
use owncord_bridge::follow;
use owncord_client::sounds::{AppSound, SoundSwitch};
use owncord_client::types::{ChannelId, OutgoingCall, RingPhase, SessionId};
use owncord_client::{SettingGroup, SettingsStore};
use owncord_ui::{Key, Text, Toast, ToastKind, UserText};
use owncord_viewmodel::{DmCallView, ViewModels, call_channel, title_of};

use crate::alerts::sounds;

/// How long the user reads how their call ended.
const OUTCOME_TIME: Duration = Duration::from_secs(6);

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
    /// Rings or stops as the settings change.
    _settings: Task<()>,
}

impl Global for Rings {}

/// Rings for the calls of `models` while the returned subscription lives;
/// `sounds` plays them.
pub fn install(store: &SettingsStore, models: &Entity<ViewModels>, cx: &mut App) -> Subscription {
    let weak = models.downgrade();
    let changes = store.subscribe(SettingGroup::Notifications);
    let settings = follow(changes, cx, move |_, cx| {
        if let Some(models) = weak.upgrade() {
            ring(&models, cx);
        }
    });
    cx.set_global(Rings {
        now: None,
        ended: None,
        outgoing: HashMap::new(),
        _settings: settings,
    });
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
    Some(UserText::new(title_of(&dm.row).to_string()).0)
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
