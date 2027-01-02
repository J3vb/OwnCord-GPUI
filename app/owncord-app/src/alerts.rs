//! Live alerts to OS notifications (design note
//! `docs/architecture/platform.md` section 5, D-44).
//!
//! Sessions queue alert inputs in [`AlertQueue`]; the pump calls [`drain`]
//! after a turn that left no deltas waiting, when the view models hold what
//! the alerts are about.
//! One [`AlertPolicy`] per signed-in session decides; a [`Notifier`] shows
//! the popup, `sounds` plays the chime and the main window asks the OS for
//! attention (the taskbar flash).
//!
//! Channel names, levels and mutes are known for every signed-in session.
//! The member list belongs to one session at a time, so in another one the
//! user's roles and the authors of activity entries are unknown.

mod call_notices;
pub mod permission;
pub mod sounds;
mod tokens;
mod view;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use gpui::{App, BorrowAppContext as _, Entity, Global, Task};
#[cfg(not(target_os = "ios"))]
use owncord_bridge::spawn_tokio;
use owncord_client::AlertQueue;
use owncord_client::notify::{ActivityEntry, Alert, AlertPolicy, Chime};
use owncord_client::platform::{self as os, NoNotifier, NoticeTarget, NoticeWords, Notifier};
use owncord_client::sounds::AppSound;
use owncord_client::types::{CallEvent, LiveAlert, SessionId, WsErrorCode, rich_of};
use owncord_ui::errors::refusal;
use owncord_ui::text::{Key, Text};
use owncord_ui::{Toast, ToastKind};
use owncord_viewmodel::ViewModels;

use crate::alerts::call_notices::CallNotices;
use crate::alerts::view::ModelView;

/// The notification state of the app: one policy per signed-in session, the
/// words, the notifier and the timer for pending mention rises.
pub struct Alerts {
    policies: HashMap<SessionId, AlertPolicy>,
    /// The server of each signed-in session, to take its notices back.
    servers: HashMap<SessionId, Arc<str>>,
    words: NoticeWords,
    notifier: Arc<dyn Notifier>,
    calls: CallNotices,
    /// The earliest due time the timer waits for, and the task that waits.
    timer: Option<(Instant, Task<()>)>,
}

impl Global for Alerts {}

/// The notice words from the app text table. The templates stay raw: their
/// `{author}`-style placeholders are filled by the notice builder, in one
/// pass.
pub fn notice_words() -> NoticeWords {
    let raw = |key| Text::new(key).template().to_owned();
    NoticeWords {
        in_place: raw(Key::NoticeInPlace),
        mentioned: raw(Key::NoticeMentioned),
        new_in: raw(Key::NoticeNewIn),
        mentioned_in: raw(Key::NoticeMentionedIn),
        in_thread: raw(Key::NoticeInThread),
        channel_fallback: raw(Key::NoticeChannelFallback),
        spoiler: raw(Key::NoticeSpoiler),
        attachment_one: raw(Key::NoticeAttachmentOne),
        attachment_other: raw(Key::NoticeAttachmentOther),
        streamer_title: raw(Key::NoticeStreamerTitle),
        streamer_body: raw(Key::NoticeStreamerBody),
        streamer_call: raw(Key::NoticeStreamerCall),
        streamer_missed_call: raw(Key::NoticeStreamerMissedCall),
        webhook_tagged: raw(Key::NoticeWebhookTagged),
        webhook_unknown: raw(Key::NoticeWebhookUnknown),
        calling: raw(Key::NoticeCalling),
        missed_call: raw(Key::NoticeMissedCall),
        voice_call: raw(Key::CallVoiceCall),
    }
}

/// The label of a notification's click action.
pub fn open_label() -> String {
    Text::new(Key::NoticeOpen).resolve().to_string()
}

/// Installs the alert state with `notifier` (the app starts with
/// [`NoNotifier`] and swaps the system one in with [`set_notifier`]).
pub fn install(notifier: Arc<dyn Notifier>, cx: &mut App) {
    cx.set_global(Alerts {
        policies: HashMap::new(),
        servers: HashMap::new(),
        words: notice_words(),
        notifier,
        calls: CallNotices::default(),
        timer: None,
    });
}

/// Installs the alert state with a notifier that shows nothing.
pub fn install_silent(cx: &mut App) {
    install(Arc::new(NoNotifier), cx);
}

/// Replaces the notifier; later popups go to it.
pub fn set_notifier(notifier: Arc<dyn Notifier>, cx: &mut App) {
    if cx.has_global::<Alerts>() {
        cx.update_global::<Alerts, _>(|a, _| a.notifier = notifier);
    }
}

/// The target of the live notice whose link carried `token`.
pub(crate) fn clicked(token: &str, cx: &App) -> Option<NoticeTarget> {
    cx.try_global::<Alerts>()?.notifier.clicked(token)
}

/// Tells the user something about the app itself, whatever the user set for
/// messages. Returns whether the desktop could show it.
pub(crate) fn tell(title: &str, body: &str, cx: &App) -> bool {
    cx.try_global::<Alerts>()
        .is_some_and(|a| a.notifier.tell(title, body))
}

/// Takes the notices of the server with `key` back: it left the saved list,
/// with or without a sign-in.
pub(crate) fn server_removed(key: &str, cx: &App) {
    if let Some(alerts) = cx.try_global::<Alerts>() {
        alerts.notifier.withdraw_server(&key.into());
    }
}

/// Sessions that have a policy now.
pub fn tracked_sessions(cx: &App) -> usize {
    cx.try_global::<Alerts>().map_or(0, |a| a.policies.len())
}

/// Whether the timer for pending mention rises is armed.
pub fn timer_armed(cx: &App) -> bool {
    cx.try_global::<Alerts>().is_some_and(|a| a.timer.is_some())
}

/// Runs what the queue holds through the policies and delivers the popups;
/// call after a pump turn that left nothing waiting.
pub fn drain(queue: &AlertQueue, models: &Entity<ViewModels>, cx: &mut App) {
    drain_at(queue, models, Instant::now(), cx);
}

/// [`drain`] at `now` (tests drive the clock).
pub fn drain_at(queue: &AlertQueue, models: &Entity<ViewModels>, now: Instant, cx: &mut App) {
    if !cx.has_global::<Alerts>() {
        return;
    }
    let batch = queue.take_all();
    cx.update_global::<Alerts, _>(|alerts, cx| {
        alerts.forget_ended(models, cx);
        alerts
            .calls
            .withdraw_ended(alerts.notifier.as_ref(), models.read(cx), cx);
        for (session, alert) in batch {
            alerts.handle(session, &alert, models, now, cx);
        }
        for (session, call) in alerts.calls.arrived(models.read(cx), now, cx) {
            let alert = LiveAlert::Call(CallEvent::Ringing(call));
            alerts.handle(session, &alert, models, now, cx);
        }
        alerts.rearm(models, cx);
    });
}

/// Polls every policy for mention rises that came due at `now` and delivers
/// them; the timer's body.
pub fn poll_at(models: &Entity<ViewModels>, now: Instant, cx: &mut App) {
    if !cx.has_global::<Alerts>() {
        return;
    }
    cx.update_global::<Alerts, _>(|alerts, cx| {
        // This poll consumes the timer: whatever stays pending (a timer that
        // woke a hair early, a session without a view) gets a new one below.
        alerts.timer = None;
        alerts.forget_ended(models, cx);
        let mut sessions: Vec<SessionId> = alerts.policies.keys().copied().collect();
        sessions.sort_unstable();
        for session in sessions {
            let Some(view) = ModelView::new(session, models.read(cx), cx) else {
                continue;
            };
            let Some(policy) = alerts.policies.get_mut(&session) else {
                continue;
            };
            for alert in policy.poll(&view, &alerts.words, now) {
                deliver(alerts.notifier.as_ref(), alert, models, cx);
            }
        }
        alerts.rearm(models, cx);
    });
}

fn deliver(notifier: &dyn Notifier, alert: Alert, models: &Entity<ViewModels>, cx: &mut App) {
    if let Some(notice) = alert.popup {
        notifier.show(notice);
    }
    if let Some(chime) = alert.chime {
        let sound = match chime {
            Chime::Mention => AppSound::Mention,
            Chime::Message => AppSound::Message,
        };
        crate::alerts::sounds::chime(sound, models.read(cx), cx);
    }
    if alert.flash {
        crate::window::main::flash(cx);
    }
}

impl Alerts {
    /// Drops the policies of sessions that are no longer signed in, with
    /// their pending rises, and takes the notices of their servers back,
    /// those of an earlier run too.
    fn forget_ended(&mut self, models: &Entity<ViewModels>, cx: &App) {
        let open = models.read(cx).servers.read(cx);
        self.policies.retain(|s, _| open.entry(*s).is_some());
        for (_, server) in self.servers.extract_if(|s, _| open.entry(*s).is_none()) {
            self.notifier.withdraw_server(&server);
        }
        for entry in open.entries() {
            if let Some(session) = entry.session {
                (self.servers.entry(session)).or_insert_with(|| Arc::clone(&entry.key));
            }
        }
    }

    fn handle(
        &mut self,
        session: SessionId,
        alert: &LiveAlert,
        models: &Entity<ViewModels>,
        now: Instant,
        cx: &mut App,
    ) {
        let Some(view) = ModelView::new(session, models.read(cx), cx) else {
            return;
        };
        let policy = self.policies.entry(session).or_default();
        let planned: Vec<Alert> = match alert {
            LiveAlert::Message(m) => {
                let rich = rich_of(&m.content);
                policy
                    .on_message(m, &rich, &view, &self.words, now)
                    .into_iter()
                    .collect()
            }
            LiveAlert::Activity(entries) => entries
                .iter()
                .filter_map(|e| {
                    let entry = ActivityEntry {
                        channel: e.channel_id,
                        message: e.message_id,
                        author: e.author_id,
                        mentions_you: e.mentions_you,
                        mentions_everyone: e.mentions_everyone,
                    };
                    policy.on_activity(&entry, &view, &self.words, now)
                })
                .collect(),
            LiveAlert::MentionCount {
                channel,
                previous,
                count,
            } => {
                policy.on_mention_count(*channel, *previous, *count, &view, now);
                Vec::new()
            }
            LiveAlert::Call(event) => {
                let notifier = self.notifier.as_ref();
                let told = self.calls.on_event(event, &view, &self.words, notifier);
                told.deliver(cx);
                return;
            }
            LiveAlert::VoiceRoomWarning(w) => {
                crate::voice::notices::room_warning(session, w, models, cx);
                return;
            }
            LiveAlert::StatusRefused => {
                crate::follow::status_notice::refused(session, models, cx);
                return;
            }
            LiveAlert::CustomStatusRefused(code) => {
                let own = [
                    (WsErrorCode::TimedOut, Key::CustomStatusTimedOut),
                    (WsErrorCode::NewMemberWait, Key::CustomStatusNewMember),
                ];
                let text = Text::new(refusal(*code, &own, Key::CustomStatusRefused));
                Toast::new(ToastKind::Error, text).show(cx);
                return;
            }
        };
        for alert in planned {
            deliver(self.notifier.as_ref(), alert, models, cx);
        }
    }

    /// Keeps one timer, at the earliest due time over all policies. Replacing
    /// the task cancels the old wait.
    fn rearm(&mut self, models: &Entity<ViewModels>, cx: &mut App) {
        let due = self
            .policies
            .values()
            .filter_map(AlertPolicy::next_due)
            .min();
        if self.timer.as_ref().map(|(at, _)| *at) == due {
            return;
        }
        self.timer = due.map(|due| {
            let weak = models.downgrade();
            let task = cx.spawn(async move |cx| {
                let wait = due.saturating_duration_since(Instant::now());
                cx.background_executor().timer(wait).await;
                if let Some(models) = weak.upgrade() {
                    cx.update(|cx| poll_at(&models, Instant::now(), cx));
                }
            });
            (due, task)
        });
    }
}

/// The iPhone's notifier. Made before GPUI runs: a tap that started the app is
/// only told to who listens before the launch is over, and GPUI starts the app
/// after that, with its first scene.
#[cfg(target_os = "ios")]
pub(crate) fn listening_notifier(events: os::PlatformEventSender) -> Arc<dyn Notifier> {
    Arc::new(os::SystemNotifier::at_once(events))
}

/// Connects to the OS notification service and swaps it in for the silent
/// notifier. The app keeps running without one.
#[cfg(not(target_os = "ios"))]
pub(crate) fn start_notifier(events: os::PlatformEventSender, cx: &mut App) {
    let options = os::NotifyOptions {
        app_name: os::DISPLAY_NAME.to_owned(),
        app_id: os::APP_ID.to_owned(),
        open_label: open_label(),
    };
    let started = spawn_tokio(cx, os::SystemNotifier::start(options, events));
    cx.spawn(async move |cx| {
        if let Ok(Some(notifier)) = started.await {
            cx.update(|cx| set_notifier(Arc::new(notifier), cx));
        }
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The app text table carries exactly the words the notice builder
    /// ships with, so moving them did not change a notification.
    #[test]
    fn the_text_table_gives_the_default_notice_words() {
        assert_eq!(notice_words(), NoticeWords::default());
    }
}
