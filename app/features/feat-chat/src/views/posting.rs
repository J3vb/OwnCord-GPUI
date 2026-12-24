//! The message boxes where the viewer may not post: read-only, with the
//! reason as the placeholder, or on a line above when the box still holds
//! text. The main pane, the DM popup and the thread panel share this.

use std::time::Duration;

use gpui::{
    App, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _, Styled as _,
    Task, Window, div,
};
use owncord_client::types::{ChannelId, PostingLock, SessionId};
use owncord_ui::{ComposerEditor, Key, Text, Theme};
use owncord_viewmodel::{TimeLabel, ViewModels, local_time, now_unix_ms, today};

/// Looks again at least this often while a timeout runs: its text names a
/// day, and timers stop while the machine sleeps.
const LOOK_AGAIN: Duration = Duration::from_secs(60);

/// Seconds as the countdown shows them: "3:12", or "1:02:03" past an hour.
fn countdown(left_ms: i64) -> String {
    let s = left_ms.max(0).saturating_add(999) / 1000;
    let (h, m, s) = (s / 3600, s / 60 % 60, s % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// What the box says under `lock` at `now_ms`; `until` names a moment.
fn lock_text(lock: PostingLock, now_ms: i64, until: impl Fn(i64) -> String) -> Text {
    match lock {
        PostingLock::TimedOut { until_ms } => {
            Text::new(Key::PostTimedOut).arg("time", until(until_ms))
        }
        PostingLock::NewMember { until_ms } => {
            Text::new(Key::PostNewMember).arg("time", countdown(until_ms - now_ms))
        }
        PostingLock::BlockedByMe => Text::new(Key::PostBlockedByMe),
        PostingLock::DmRefused => Text::new(Key::PostDmRefused),
        PostingLock::VoiceChatOff => Text::new(Key::PostVoiceChatOff),
        PostingLock::AnnouncementOnly => Text::new(Key::PostAnnouncementOnly),
        PostingLock::NotAllowed => Text::new(Key::PostNotAllowed),
    }
}

/// The moment `ms` (Unix ms) as a message's time is written.
pub(super) fn moment(m: &ViewModels, ms: i64, cx: &App) -> String {
    let (tz, times) = (m.tz(), m.times.read(cx));
    match local_time(ms.div_euclid(1000), tz).map(|t| times.time_label(t, today(tz))) {
        Some(TimeLabel::Today(t) | TimeLabel::Yesterday(t) | TimeLabel::Other(t)) => t,
        None => String::new(),
    }
}

/// Why the viewer may join no voice channel of `session` now.
pub(super) fn join_refusal(m: &ViewModels, session: SessionId, cx: &App) -> Option<Text> {
    let (key, until_ms) = match m.joining_lock(session, now_unix_ms(), cx)? {
        PostingLock::TimedOut { until_ms } => (Key::VoiceTimedOutUntil, until_ms),
        PostingLock::NewMember { until_ms } => (Key::VoiceNewMemberUntil, until_ms),
        _ => return None,
    };
    Some(Text::new(key).arg("time", moment(m, until_ms, cx)))
}

/// Why the viewer may not post in `channel` now.
pub(super) fn lock_reason(
    models: &Entity<ViewModels>,
    session: SessionId,
    channel: ChannelId,
    cx: &App,
) -> Option<Text> {
    let (m, now_ms) = (models.read(cx), now_unix_ms());
    let lock = m.posting_lock(session, channel, now_ms, cx)?;
    Some(lock_text(lock, now_ms, |ms| moment(m, ms, cx)))
}

/// When the text of `lock` changes on its own: the countdown's next second,
/// or the end of the timeout.
fn next_look(lock: PostingLock, now_ms: i64) -> Option<Duration> {
    let ms = match lock {
        PostingLock::NewMember { until_ms } => (until_ms - now_ms - 1).rem_euclid(1000) + 1,
        PostingLock::TimedOut { until_ms } => until_ms - now_ms,
        _ => return None,
    };
    let wait = Duration::from_millis(u64::try_from(ms).unwrap_or(0).max(1));
    Some(wait.min(LOOK_AGAIN))
}

/// One message box's lock.
#[derive(Default)]
pub(crate) struct PostingGate {
    reason: Option<Text>,
    lock: Option<PostingLock>,
    look_again: Option<Task<()>>,
}

impl PostingGate {
    /// Whether the viewer may not post here.
    pub(crate) fn locked(&self) -> bool {
        self.reason.is_some()
    }

    /// Whether the answer for `target` is another one than the box shows.
    pub(crate) fn moved(
        &self,
        models: &Entity<ViewModels>,
        target: Option<(SessionId, ChannelId)>,
        cx: &App,
    ) -> bool {
        let m = models.read(cx);
        target.and_then(|(s, c)| m.posting_lock(s, c, now_unix_ms(), cx)) != self.lock
    }

    /// Asks again for the conversation shown (`target`) and locks or opens
    /// `composer`. Returns the reason, to show as the placeholder. `again`
    /// runs when the reason may have changed on its own.
    pub(crate) fn refresh<V: 'static>(
        &mut self,
        models: &Entity<ViewModels>,
        target: Option<(SessionId, ChannelId)>,
        composer: &ComposerEditor,
        again: fn(&mut V, &mut Window, &mut Context<V>),
        window: &mut Window,
        cx: &mut Context<V>,
    ) -> Option<Text> {
        let now_ms = now_unix_ms();
        let m = models.read(cx);
        let lock = target.and_then(|(s, c)| m.posting_lock(s, c, now_ms, cx));
        self.lock = lock;
        let reason = lock.map(|l| lock_text(l, now_ms, |ms| moment(m, ms, cx)));
        self.look_again = lock.and_then(|l| next_look(l, now_ms)).map(|wait| {
            cx.spawn_in(window, async move |this, cx| {
                cx.background_executor().timer(wait).await;
                this.update_in(cx, again).ok();
            })
        });
        if self.reason != reason {
            composer.set_locked(reason.is_some(), window, cx);
            self.reason.clone_from(&reason);
            cx.notify();
        }
        reason
    }

    /// The reason above a box that still holds text, where the placeholder
    /// does not show.
    pub(crate) fn line(&self, composer: &ComposerEditor, cx: &App) -> Option<impl IntoElement> {
        let reason = self.reason.as_ref()?;
        if composer.value(cx).is_empty() {
            return None;
        }
        let t = *Theme::of(cx);
        Some(
            div()
                .debug_selector(|| "posting-reason".into())
                .px(t.space.s3)
                .py(t.space.s1)
                .text_size(t.text.sm)
                .text_color(t.colors.text_muted)
                .child(reason.resolve()),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_countdown_and_when_it_moves() {
        assert_eq!(countdown(192_000), "3:12");
        assert_eq!(countdown(191_001), "3:12", "rounded up");
        assert_eq!(countdown(3_723_000), "1:02:03");
        assert_eq!(countdown(0), "0:00");
        let wait = |until_ms| PostingLock::NewMember { until_ms };
        let ms = Duration::from_millis;
        assert_eq!(next_look(wait(10_250), 0), Some(ms(250)));
        assert_eq!(next_look(wait(10_000), 0), Some(ms(1000)));
        let timeout = |until_ms| PostingLock::TimedOut { until_ms };
        assert_eq!(next_look(timeout(5_000), 0), Some(ms(5_000)));
        assert_eq!(next_look(timeout(9_000_000), 0), Some(LOOK_AGAIN));
        assert_eq!(next_look(PostingLock::NotAllowed, 0), None);
    }
}
