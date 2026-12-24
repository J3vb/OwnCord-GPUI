//! Live alerts to OS notifications (design note
//! `docs/architecture-notes/platform.md` section 5, D-44).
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

mod tokens;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use gpui::{App, BorrowAppContext as _, Entity, Global, Task};
use owncord_client::AlertQueue;
use owncord_client::notify::{
    ActivityEntry, Alert, AlertPolicy, AlertPrefs, AlertView, Chime, Level, PlaceInfo, RunKind,
};
use owncord_client::platform::{NoNotifier, NoticeTarget, NoticeWords, Notifier};
use owncord_client::sounds::AppSound;
use owncord_client::types::{
    CallEvent, ChannelId, HistoryEdge, LiveAlert, MessageId, MessageKey, RoleId, SessionId, UserId,
    WindowKey, WsErrorCode, rich_of,
};
use owncord_ui::errors::refusal;
use owncord_ui::text::{Key, Text};
use owncord_ui::{Toast, ToastKind};
use owncord_viewmodel::ViewModels;

use crate::call_alerts::CallNotices;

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

/// The notice words from the app text table (English until catalogs land).
/// The templates stay raw: their `{author}`-style placeholders are filled by
/// the notice builder, in one pass.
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
        crate::sounds::chime(sound, models.read(cx), cx);
    }
    if alert.flash {
        crate::platform::flash(cx);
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
                crate::call_alerts::room_warning(session, w, models, cx);
                return;
            }
            LiveAlert::StatusRefused => {
                crate::status_notice::refused(session, models, cx);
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

/// What the policy asks of one session, answered from the view models.
pub(crate) struct ModelView<'a> {
    cx: &'a App,
    models: &'a ViewModels,
    session: SessionId,
    me: UserId,
    key: Arc<str>,
    label: Option<String>,
    /// The session's members, whether or not it is shown.
    members: Option<&'a owncord_viewmodel::MemberList>,
}

impl<'a> ModelView<'a> {
    /// `None` when the session is not signed in or its user is unknown (own
    /// messages could not be told apart).
    fn new(session: SessionId, models: &'a ViewModels, cx: &'a App) -> Option<Self> {
        let servers = models.servers.read(cx);
        let entry = servers.entry(session)?;
        let me = entry.user?;
        let signed_in = servers
            .entries()
            .iter()
            .filter(|e| e.session.is_some())
            .count();
        Some(Self {
            cx,
            models,
            session,
            me,
            key: Arc::clone(&entry.key),
            label: (signed_in > 1).then(|| {
                owncord_ui::streamer::server_text(&entry.key, &entry.name, cx).to_string()
            }),
            members: models.members_of(session, cx),
        })
    }

    fn member(&self, user: UserId) -> Option<&'a owncord_viewmodel::Member> {
        self.members?.members().iter().find(|m| m.user == user)
    }

    /// Whether the call in the DM `channel` rings here.
    pub(crate) fn rings(&self, channel: ChannelId) -> bool {
        let calls = self.models.calls.read(self.cx);
        (calls.of(self.session).and_then(|c| c.incoming.as_ref()))
            .is_some_and(|c| c.channel == channel)
    }

    /// The name of `channel` when it is a group DM.
    pub(crate) fn group_name(&self, channel: ChannelId) -> Option<String> {
        let direct = self.models.direct.read(self.cx);
        let dm = direct.entry(self.session, channel)?;
        dm.row.is_group.then(|| dm.title.to_string())
    }

    fn navigator(&self) -> &'a owncord_viewmodel::Navigator {
        self.models.navigator.read(self.cx)
    }

    /// This session's navigator while nothing covers its chat: under the
    /// Settings window no conversation is open to the reader.
    fn uncovered(&self) -> Option<&'a owncord_viewmodel::Navigator> {
        let nav = self.navigator();
        (nav.session() == Some(self.session) && nav.settings().is_none()).then_some(nav)
    }

    /// Whether the loaded rows of the open conversation `channel` go up to
    /// the newest message. Scrolled up they still do, and so does one whose
    /// rows are on their way; after a jump deep into its history they do not.
    fn reaches_live_tail(&self, channel: ChannelId) -> bool {
        (self.models.open_window(WindowKey(channel)))
            .is_none_or(|w| w.read(self.cx).newer() == HistoryEdge::End)
    }
}

impl AlertView for ModelView<'_> {
    fn me(&self) -> UserId {
        self.me
    }

    fn has_role(&self, role: RoleId) -> bool {
        self.member(self.me)
            .is_some_and(|m| m.row.role_ids.contains(&role))
    }

    fn place(&self, channel: ChannelId) -> Option<PlaceInfo> {
        let name = |id| {
            let row = self.models.channel(self.session, id)?;
            Some(row.name.to_string())
        };
        if let Some(name) = name(channel) {
            return Some(PlaceInfo::Channel { name });
        }
        if let Some(dm) = self
            .models
            .direct
            .read(self.cx)
            .entry(self.session, channel)
        {
            return Some(PlaceInfo::Dm {
                name: dm.title.to_string(),
            });
        }
        let thread = self
            .models
            .threads
            .read(self.cx)
            .get(self.session, channel)?;
        Some(PlaceInfo::Thread {
            parent: thread.parent,
            parent_name: name(thread.parent)?,
            name: thread.name.to_string(),
            watching: self
                .uncovered()
                .is_some_and(|nav| nav.thread_panel() == Some(channel)),
            followed: thread.following == Some(true),
        })
    }

    fn blocked(&self, user: UserId) -> bool {
        (self.models.blocks.read(self.cx)).is_blocked(self.session, user)
    }

    fn user_name(&self, user: UserId) -> Option<String> {
        self.member(user).map(|m| m.name.to_string())
    }

    fn token_text(&self, token: &RunKind) -> Option<String> {
        tokens::text(self, token)
    }

    fn level(&self, channel: ChannelId) -> Level {
        self.models.notify_level(self.session, channel, self.cx)
    }

    fn muted(&self, channel: ChannelId) -> bool {
        self.models.muted(self.session, channel, self.cx).is_some()
    }

    fn prefs(&self) -> AlertPrefs {
        crate::notifications::prefs(self.cx)
    }

    fn dnd(&self) -> bool {
        crate::sounds::dnd_at(self.models, self.session, self.cx)
    }

    fn window_focused(&self) -> bool {
        self.navigator().window_focused()
    }

    fn main_channel(&self) -> Option<ChannelId> {
        // Not a chat hidden beside a call, which nobody reads.
        self.uncovered()?.visible_panes().main_channel
    }

    fn main_at_live_tail(&self) -> bool {
        self.main_channel()
            .is_some_and(|c| self.reaches_live_tail(c))
    }

    fn dm_popup(&self) -> Option<(ChannelId, bool)> {
        let dm = self.uncovered()?.open_dm()?;
        Some((dm, self.reaches_live_tail(dm)))
    }

    fn watermark(&self, channel: ChannelId) -> Option<MessageId> {
        let window = self.models.open_window(WindowKey(channel))?.read(self.cx);
        if window.session() != Some(self.session) {
            return None;
        }
        window.rows().iter().rev().find_map(|r| match r.row.key {
            MessageKey::Server(id) => Some(id),
            MessageKey::Local(_) => None,
        })
    }

    fn streamer_mode(&self) -> bool {
        owncord_ui::streamer::on(self.cx)
    }

    fn server_key(&self) -> Arc<str> {
        Arc::clone(&self.key)
    }

    fn session(&self) -> SessionId {
        self.session
    }

    fn server_label(&self) -> Option<String> {
        self.label.clone()
    }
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
