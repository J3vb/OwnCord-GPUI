//! The settings of a channel (UI-110): one column of them, with one Save for
//! all.
//!
//! A setting the user did not touch follows the server while the dialog is
//! open, and only touched ones are sent: what somebody else changes
//! meanwhile is neither hidden nor undone. Those rules are J3vb/OwnCord's
//! (AGPL-3.0): `Client/src/features/channels/editChannelDialog.ts`,
//! `editChannelFields.ts` and `editChannelPassword.ts`.

use std::sync::Arc;

use gpui::{
    AnyWindowHandle, App, AppContext as _, Context, Entity, FocusHandle, ScrollHandle, Window,
};
use owncord_client::types::{
    CategoryId, ChannelCategory, ChannelChanges, ChannelId, ChannelKind, ChannelOp,
    ChannelPassword, ChannelRow,
};
use owncord_ui::dialog::{close_later, tell_if_closed};
use owncord_ui::kit::{IconName, MenuItem};
use owncord_ui::overlay::OnDismiss;
use owncord_ui::{FieldEvent, Key, Text, TextField};
use owncord_viewmodel::Right;

use super::channel_fields::{MAX_NAME_CHARS, MAX_USERS, limit};
use super::channel_menu::MenuSource;
use super::content::ForumSettings;
use super::create_channel::MAX_TOPIC_CHARS;
use super::refused::{channel_change, close_without, keep_changed};

/// The server's caps.
const MAX_VIDEO: u32 = 99;
const MAX_PASSWORD_CHARS: usize = 64;

mod form;

/// The choices of slow mode, in seconds.
const SLOW: [u32; 14] = [
    0, 5, 10, 15, 30, 60, 120, 300, 600, 900, 1800, 3600, 7200, 21600,
];

/// The choices of the chat beside a call.
const TEXT_CHAT: [(Option<bool>, Key); 3] = [
    (None, Key::ChannelTextChatFollow),
    (Some(true), Key::ChannelTextChatOn),
    (Some(false), Key::ChannelTextChatOff),
];

/// What happens to the password on Save.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Password {
    Keep,
    /// The field has the new one.
    Type,
    Remove,
}

impl MenuSource {
    /// "Edit channel" for `channel`; none without the right to manage
    /// channels.
    pub(super) fn edit_channel_item(&self, channel: ChannelId, cx: &App) -> Option<MenuItem> {
        let m = self.models.read(cx);
        if !m.rights(self.session, cx).has(Right::MANAGE_CHANNELS) {
            return None;
        }
        m.channel(self.session, channel)?;
        let source = self.clone();
        let item = MenuItem::new(Text::new(Key::ChannelEdit), move |window, cx| {
            EditChannel::open(&source, channel, window, cx);
        });
        Some(item.icon(IconName::Pencil))
    }
}

/// The settings that are no text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Picked {
    category: Option<CategoryId>,
    slow_mode: u32,
    nsfw: bool,
    text_chat: Option<bool>,
    join_to_create: bool,
}

impl Picked {
    fn of(row: &ChannelRow) -> Self {
        Self {
            category: row.category_id,
            slow_mode: row.slow_mode,
            nsfw: row.nsfw,
            text_chat: row.text_chat,
            join_to_create: row.voice.join_to_create,
        }
    }
}

/// The dialog.
struct EditChannel {
    source: MenuSource,
    window: AnyWindowHandle,
    focus: FocusHandle,
    /// The channel as the server last told it.
    row: Arc<ChannelRow>,
    /// Where the column of settings is.
    scroll: ScrollHandle,
    name: TextField,
    topic: TextField,
    users: TextField,
    video: TextField,
    password: TextField,
    picked: Picked,
    on_password: Password,
    /// Another feature's part, once it was opened.
    forum: Option<ForumSettings>,
    /// The unsaved changes of the forum's part the user was told of.
    warned: Option<u64>,
    error: Option<Text>,
    busy: bool,
    _subs: Vec<gpui::Subscription>,
}

/// What the text fields show for `row`: name, topic, user and video limit.
fn texts(row: &ChannelRow) -> [String; 4] {
    [
        row.name.to_string(),
        row.topic.as_deref().unwrap_or_default().to_owned(),
        row.voice.max_users.to_string(),
        row.voice.max_video.to_string(),
    ]
}

/// How long people wait between messages: "Off", "1 minute", "6 hours".
pub(super) fn slow_label(seconds: u32) -> Text {
    let (one, many, count) = match seconds {
        0 => return Text::new(Key::ChannelSlowOff),
        1 => return Text::new(Key::RelSecond),
        s if s % 3600 == 0 => (Key::ChannelSlowHour, Key::ChannelSlowHours, s / 3600),
        s if s % 60 == 0 => (Key::ChannelSlowMinute, Key::ChannelSlowMinutes, s / 60),
        s => return Text::new(Key::ChannelSlowSeconds).arg("count", s.to_string()),
    };
    match count {
        1 => Text::new(one),
        n => Text::new(many).arg("count", n.to_string()),
    }
}

impl EditChannel {
    fn open(source: &MenuSource, channel: ChannelId, window: &mut Window, cx: &mut App) {
        let m = source.models.read(cx);
        let Some(row) = m.channel(source.session, channel).cloned() else {
            return;
        };
        let tree = m.shown_tree().clone();
        let field = |key, masked, window: &mut Window, cx: &mut App| {
            TextField::new(Text::new(key), masked, window, cx)
        };
        let name = field(Key::ChannelName, false, window, cx);
        let topic = field(Key::ChannelTopicPlaceholder, false, window, cx);
        let users = TextField::new(Text::new(Key::ChannelUserLimit), false, window, cx);
        let video = TextField::new(Text::new(Key::ChannelVideoLimit), false, window, cx);
        let password = field(Key::ChannelPasswordLabel, true, window, cx);
        for (field, text) in [&name, &topic, &users, &video].into_iter().zip(texts(&row)) {
            field.set_value(text, window, cx);
        }
        let handle = window.window_handle();
        let dialog = cx.new(|cx| {
            let on = |this: &mut Self, ev, window: &mut Window, cx: &mut Context<Self>| match ev {
                FieldEvent::Submit => this.submit(window, cx),
                FieldEvent::Changed => cx.notify(),
            };
            let mut subs: Vec<_> = [&name, &topic, &users, &video, &password]
                .map(|f| f.subscribe(window, cx, on))
                .into();
            subs.push(cx.observe_in(&tree, window, |this, _, window, cx| {
                this.follow(window, cx);
            }));
            let (models, right) = (&source.models, Right::MANAGE_CHANNELS);
            subs.extend(close_without(
                models,
                source.session,
                right,
                Self::close,
                cx,
            ));
            // Whatever was changed, a field or a choice, draws the dialog.
            subs.push(cx.observe_self(|this, cx| {
                let same = |c: ChannelChanges| c == ChannelChanges::default();
                let changed = !this.changes(cx).is_ok_and(same);
                keep_changed(&this.source.overlay, changed, cx);
            }));
            Self {
                source: source.clone(),
                window: handle,
                focus: cx.focus_handle(),
                picked: Picked::of(&row),
                row,
                scroll: ScrollHandle::new(),
                name,
                topic,
                users,
                video,
                password,
                on_password: Password::Keep,
                forum: None,
                warned: None,
                error: None,
                busy: false,
                _subs: subs,
            }
        });
        Self::add_forum(&dialog, window, cx);
        Self::show(&dialog, window, cx);
        dialog.read(cx).name.clone().focus(window, cx);
    }

    /// A forum's settings are a part another feature builds.
    fn add_forum(dialog: &Entity<Self>, window: &mut Window, cx: &mut App) {
        let d = dialog.read(cx);
        if d.row.kind != ChannelKind::Forum {
            return;
        }
        let (session, channel) = (d.source.session, d.row.id);
        let Some(build) = d.source.forum_settings.clone() else {
            return;
        };
        let forum = build(session, channel, window, cx);
        dialog.update(cx, |d, _| d.forum = forum);
    }

    /// Escape and a click outside ask as Cancel does: the dialog comes back
    /// when there is something to say first.
    fn show(dialog: &Entity<Self>, window: &mut Window, cx: &mut App) {
        let host = dialog.read(cx).source.overlay.clone();
        let again = dialog.clone();
        let left: OnDismiss = Box::new(move |window, cx| {
            if again.update(cx, |d, cx| d.warns(cx)) {
                Self::show(&again, window, cx);
            }
        });
        drop(host.update(cx, |o, cx| {
            o.push(dialog.clone().into(), Some(left), window, cx);
        }));
    }

    /// Whether the user has yet to hear that the forum's part holds changes;
    /// says so once.
    fn warns(&mut self, cx: &mut Context<Self>) -> bool {
        let unsaved = (self.forum.as_ref()).and_then(|f| (f.unsaved)(cx));
        let warns = unsaved.is_some() && unsaved != self.warned;
        self.warned = unsaved;
        if warns {
            self.scroll.scroll_to_bottom();
            self.error = Some(Text::new(Key::ChannelForumUnsaved));
            cx.notify();
        }
        warns
    }

    /// Cancel, the cross, and a Save that went through.
    fn leave(&mut self, cx: &mut Context<Self>) {
        if !self.warns(cx) {
            self.close(cx);
        }
    }

    fn close(&self, cx: &mut Context<Self>) {
        close_later(&self.source.overlay, cx.entity_id(), self.window, cx);
    }

    /// The server told the channel again: what the user did not touch
    /// follows it. A channel that is gone closes the dialog.
    fn follow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let m = self.source.models.read(cx);
        let Some(next) = m.channel(self.source.session, self.row.id).cloned() else {
            self.close(cx);
            return;
        };
        if next == self.row {
            return;
        }
        let old = std::mem::replace(&mut self.row, next);
        let fields = [&self.name, &self.topic, &self.users, &self.video];
        let told = texts(&old).into_iter().zip(texts(&self.row));
        for (field, (before, now)) in fields.into_iter().zip(told) {
            if before != now && field.value(cx) == before.as_str() {
                field.set_value(now, window, cx);
            }
        }
        fn keep<T: PartialEq>(mine: &mut T, before: T, now: T) {
            if *mine == before {
                *mine = now;
            }
        }
        let (mine, was, now) = (&mut self.picked, Picked::of(&old), Picked::of(&self.row));
        keep(&mut mine.category, was.category, now.category);
        keep(&mut mine.slow_mode, was.slow_mode, now.slow_mode);
        keep(&mut mine.nsfw, was.nsfw, now.nsfw);
        keep(&mut mine.text_chat, was.text_chat, now.text_chat);
        keep(
            &mut mine.join_to_create,
            was.join_to_create,
            now.join_to_create,
        );
        // Somebody else set or removed the password: what was going to
        // happen to it no longer means the same.
        if old.voice.locked != self.row.voice.locked
            && (self.row.voice.locked || self.on_password == Password::Remove)
        {
            self.set_password(Password::Keep, window, cx);
        }
        cx.notify();
    }

    fn set_password(&mut self, to: Password, window: &mut Window, cx: &mut Context<Self>) {
        self.on_password = to;
        self.password.set_value("", window, cx);
        if to == Password::Type {
            self.password.focus(window, cx);
        } else if ![&self.name, &self.topic, &self.users, &self.video]
            .map(|f| f.is_focused(window, cx))
            .contains(&true)
        {
            // The password's field and buttons go, and Escape with them.
            window.focus(&self.focus, cx);
        }
        cx.notify();
    }

    /// The category picked. One that somebody deleted meanwhile was not.
    fn category(&self, cx: &App) -> Option<CategoryId> {
        let tree = (self.source.models.read(cx)).tree_of(self.source.session, cx);
        let gone = |id| tree.is_some_and(|t| !t.has_category(id));
        match self.picked.category {
            Some(id) if gone(id) => self.row.category_id,
            picked => picked,
        }
    }

    fn is_voice(&self) -> bool {
        self.row.kind == ChannelKind::Voice
    }

    /// What Save would send, or what is wrong.
    fn changes(&self, cx: &App) -> Result<ChannelChanges, Text> {
        let chars = |text: &str, most: usize| {
            if text.chars().count() > most {
                return Err(Text::new(Key::CategoryNameTooLong).arg("max", most.to_string()));
            }
            Ok(())
        };
        let [was_name, was_topic, ..] = texts(&self.row);
        let name = self.name.value(cx).trim().to_owned();
        let topic = self.topic.value(cx).trim().to_owned();
        if name.is_empty() {
            return Err(Text::new(Key::ChannelNameRequired));
        }
        chars(&name, MAX_NAME_CHARS)?;
        chars(&topic, MAX_TOPIC_CHARS)?;
        let (mine, was) = (self.picked, Picked::of(&self.row));
        let mut changes = ChannelChanges {
            name: (name != was_name).then_some(name),
            topic: (topic != was_topic).then_some(topic),
            slow_mode: (mine.slow_mode != was.slow_mode).then_some(mine.slow_mode),
            nsfw: (mine.nsfw != was.nsfw).then_some(mine.nsfw),
            ..ChannelChanges::default()
        };
        let category = self.category(cx);
        if category != was.category {
            changes.category = category.map_or(ChannelCategory::None, ChannelCategory::Is);
        }
        if !self.is_voice() {
            return Ok(changes);
        }
        let limit = |field: &TextField, most: u32, was: u32| match limit(&field.value(cx), most) {
            Some(now) => Ok((now != was).then_some(now)),
            None => Err(Text::new(Key::ChannelLimitRange).arg("max", most.to_string())),
        };
        changes.max_users = limit(&self.users, MAX_USERS, self.row.voice.max_users)?;
        changes.max_video = limit(&self.video, MAX_VIDEO, self.row.voice.max_video)?;
        changes.text_chat = (mine.text_chat != was.text_chat).then_some(mine.text_chat);
        changes.join_to_create =
            (mine.join_to_create != was.join_to_create).then_some(mine.join_to_create);
        let password = self.password.value(cx).to_string();
        chars(&password, MAX_PASSWORD_CHARS)?;
        changes.password = match self.on_password {
            Password::Remove => Some(ChannelPassword::default()),
            Password::Type if !password.is_empty() => Some(ChannelPassword::new(password)),
            _ => None,
        };
        Ok(changes)
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        cx.notify();
        let changes = match self.changes(cx) {
            Ok(changes) => changes,
            Err(text) => {
                self.error = Some(text);
                return;
            }
        };
        self.error = None;
        if changes == ChannelChanges::default() {
            self.leave(cx);
            return;
        }
        self.busy = true;
        let op = ChannelOp::EditChannel {
            channel: self.row.id,
            changes: Box::new(changes),
        };
        let answer = (self.source.chat).manage_channels(self.source.session, op, cx);
        cx.spawn_in(window, async move |me, cx| {
            let why = |e| Text::new(channel_change(e, Key::ChannelUpdateFailed));
            let why = answer.await.err().map(why);
            let told = me.update_in(cx, |d, _, cx| {
                d.busy = false;
                d.error.clone_from(&why);
                if d.error.is_none() {
                    d.leave(cx);
                }
                cx.notify();
            });
            cx.update(|_, cx| tell_if_closed(&told, why, cx)).ok();
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slow_mode_reads_as_time() {
        let read = |s| slow_label(s).resolve().to_string();
        let all = [0, 1, 45, 60, 90, 600, 3600, 21600].map(read);
        assert_eq!(
            all,
            [
                "Off",
                "1 second",
                "45 seconds",
                "1 minute",
                "90 seconds",
                "10 minutes",
                "1 hour",
                "6 hours"
            ]
        );
    }
}
