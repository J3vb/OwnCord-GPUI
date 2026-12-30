//! The settings of a channel (UI-110): General, Chat and, for a voice
//! channel, Voice on the left, with one Save for all of them.
//!
//! A setting the user did not touch follows the server while the dialog is
//! open, and only touched ones are sent: what somebody else changes
//! meanwhile is neither hidden nor undone. Those rules are J3vb/OwnCord's
//! (AGPL-3.0): `Client/src/features/channels/editChannelDialog.ts`,
//! `editChannelFields.ts` and `editChannelPassword.ts`.

use std::sync::Arc;

use gpui::{
    AnyElement, AnyWindowHandle, App, AppContext as _, ClickEvent, Context, Entity, FocusHandle,
    FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, px,
};
use owncord_client::types::{
    CategoryId, ChannelCategory, ChannelChanges, ChannelId, ChannelKind, ChannelOp,
    ChannelPassword, ChannelRow,
};
use owncord_ui::dialog::{buttons, close_later, error_line, tell_if_closed};
use owncord_ui::kit::{Button, ButtonKind, IconName, MenuItem, Toggle, icon};
use owncord_ui::overlay::OnDismiss;
use owncord_ui::scroll_bar::{Bar, WithBar as _};
use owncord_ui::{FieldEvent, Ground, Key, Text, TextField, Theme};
use owncord_viewmodel::Right;

use super::channel_fields::{MAX_NAME_CHARS, MAX_USERS, label, limit};
use super::channel_menu::MenuSource;
use super::content::ForumSettings;
use super::create_channel::{MAX_TOPIC_CHARS, category_button};
use super::panels::glyph;
use super::refused::{channel_change, close_without, keep_changed};

/// The server's caps.
const MAX_VIDEO: u32 = 99;
const MAX_PASSWORD_CHARS: usize = 64;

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Part {
    General,
    Chat,
    Voice,
    Forum,
}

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
    part: Part,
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
                part: Part::General,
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
        Self::show(&dialog, window, cx);
        dialog.read(cx).name.clone().focus(window, cx);
    }

    /// Escape and a click outside ask as Cancel does: the dialog comes back
    /// when there is something to say first.
    fn show(dialog: &Entity<Self>, window: &mut Window, cx: &mut App) {
        let host = dialog.read(cx).source.overlay.clone();
        let again = dialog.clone();
        let left: OnDismiss = Box::new(move |window, cx| {
            if again.update(cx, |d, cx| d.warns(window, cx)) {
                Self::show(&again, window, cx);
            }
        });
        drop(host.update(cx, |o, cx| {
            o.push(dialog.clone().into(), Some(left), window, cx);
        }));
    }

    /// Whether the user has yet to hear that the forum's part holds changes;
    /// says so once.
    fn warns(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let unsaved = (self.forum.as_ref()).and_then(|f| (f.unsaved)(cx));
        let warns = unsaved.is_some() && unsaved != self.warned;
        self.warned = unsaved;
        if warns {
            self.show_part(Part::Forum, window, cx);
            self.error = Some(Text::new(Key::ChannelForumUnsaved));
        }
        warns
    }

    /// Cancel, the cross, and a Save that went through.
    fn leave(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.warns(window, cx) {
            self.close(cx);
        }
    }

    fn open_part(&mut self, part: Part, window: &mut Window, cx: &mut Context<Self>) {
        if part == Part::Forum && self.forum.is_none() {
            let build = self.source.forum_settings.clone();
            self.forum = build.and_then(|b| b(self.source.session, self.row.id, window, cx));
            if self.forum.is_none() {
                return;
            }
        }
        self.show_part(part, window, cx);
    }

    fn show_part(&mut self, part: Part, window: &mut Window, cx: &mut Context<Self>) {
        if self.part != part {
            self.part = part;
            // The field that had it is gone, and Escape with it.
            window.focus(&self.focus, cx);
        }
        cx.notify();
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
        } else if self.part == Part::Voice
            && ![&self.users, &self.video]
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

    /// What Save would send, or the part to look at and what is wrong there.
    fn changes(&self, cx: &App) -> Result<ChannelChanges, (Part, Text)> {
        let chars = |text: &str, most: usize, part| {
            if text.chars().count() > most {
                let text = Text::new(Key::CategoryNameTooLong).arg("max", most.to_string());
                return Err((part, text));
            }
            Ok(())
        };
        let [was_name, was_topic, ..] = texts(&self.row);
        let name = self.name.value(cx).trim().to_owned();
        let topic = self.topic.value(cx).trim().to_owned();
        if name.is_empty() {
            return Err((Part::General, Text::new(Key::ChannelNameRequired)));
        }
        chars(&name, MAX_NAME_CHARS, Part::General)?;
        chars(&topic, MAX_TOPIC_CHARS, Part::General)?;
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
            None => {
                let text = Text::new(Key::ChannelLimitRange).arg("max", most.to_string());
                Err((Part::Voice, text))
            }
        };
        changes.max_users = limit(&self.users, MAX_USERS, self.row.voice.max_users)?;
        changes.max_video = limit(&self.video, MAX_VIDEO, self.row.voice.max_video)?;
        changes.text_chat = (mine.text_chat != was.text_chat).then_some(mine.text_chat);
        changes.join_to_create =
            (mine.join_to_create != was.join_to_create).then_some(mine.join_to_create);
        let password = self.password.value(cx).to_string();
        chars(&password, MAX_PASSWORD_CHARS, Part::Voice)?;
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
            Err((part, text)) => {
                self.show_part(part, window, cx);
                self.error = Some(text);
                return;
            }
        };
        self.error = None;
        if changes == ChannelChanges::default() {
            self.leave(window, cx);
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
            let told = me.update_in(cx, |d, window, cx| {
                d.busy = false;
                d.error.clone_from(&why);
                if d.error.is_none() {
                    d.leave(window, cx);
                }
                cx.notify();
            });
            cx.update(|_, cx| tell_if_closed(&told, why, cx)).ok();
        })
        .detach();
    }

    /// The parts, and Delete Channel under them.
    fn parts(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let all = [
            (Part::General, IconName::Settings, Key::ChannelPartGeneral),
            (Part::Chat, IconName::MessageSquare, Key::ChannelPartChat),
            (Part::Voice, IconName::Volume2, Key::ChannelPartVoice),
            (Part::Forum, IconName::MessagesSquare, Key::ChannelPartForum),
        ];
        let line = |id: &'static str, mark: IconName, text: Key| {
            owncord_ui::pressable(div().id(id), cx)
                .debug_selector(move || id.into())
                .px(t.space.s3)
                .py(px(6.))
                .flex()
                .items_center()
                .gap(t.space.s2)
                .rounded(t.radius.sm)
                .cursor_pointer()
                .hover(move |s| s.bg(c.bg_hover))
                .child(icon(mark).size(px(15.)))
                .child(Text::new(text).resolve())
        };
        let mut rows = Vec::new();
        for (part, mark, text) in all {
            let has = match part {
                Part::General | Part::Chat => true,
                Part::Voice => self.is_voice(),
                Part::Forum => {
                    self.row.kind == ChannelKind::Forum && self.source.forum_settings.is_some()
                }
            };
            if !has {
                continue;
            }
            let id = match part {
                Part::General => "edit-part-general",
                Part::Chat => "edit-part-chat",
                Part::Voice => "edit-part-voice",
                Part::Forum => "edit-part-forum",
            };
            let on = self.part == part;
            rows.push(
                line(id, mark, text)
                    .text_color(if on { c.header_primary } else { c.text_muted })
                    .border_l_2()
                    .border_color(if on { c.accent } else { c.accent.opacity(0.) })
                    .when(on, |d| d.bg(c.bg_active).font_weight(FontWeight::SEMIBOLD))
                    .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                        // The keyboard stays on the part, to go on from there.
                        let row = window.focused(cx).filter(|_| event.is_keyboard());
                        this.open_part(part, window, cx);
                        if let Some(row) = row {
                            window.focus(&row, cx);
                        }
                    })),
            );
        }
        div()
            .w(px(188.))
            .flex_none()
            .p(t.space.s2)
            .flex()
            .flex_col()
            .gap(px(2.))
            .border_r_1()
            .border_color(c.border)
            .text_size(t.text.md)
            .children(rows)
            .child(div().flex_1())
            .child(
                line("edit-delete-channel", IconName::Trash, Key::ChannelDelete)
                    .text_color(c.text_danger)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.source.ask_delete_channel(this.row.id, window, cx);
                    })),
            )
            .into_any_element()
    }

    fn general(&self, cx: &mut Context<Self>) -> Vec<gpui::Div> {
        let t = *Theme::of(cx);
        let name = self.name.value(cx).trim().chars().count();
        let topic = self.topic.value(cx).trim().chars().count();
        let me = cx.entity().downgrade();
        let tree = self.source.models.read(cx).tree_of(self.source.session, cx);
        vec![
            div()
                .child(label(&t, Key::ChannelName, Some((name, MAX_NAME_CHARS))))
                .child(self.name.render("edit-channel-name".into())),
            div()
                .child(label(
                    &t,
                    Key::ChannelTopicOptional,
                    Some((topic, MAX_TOPIC_CHARS)),
                ))
                .child(self.topic.render("edit-channel-topic".into())),
            div()
                .child(label(&t, Key::ChannelCategory, None))
                .child(category_button(
                    "edit-channel-category",
                    tree,
                    self.category(cx),
                    move |category, cx| {
                        me.update(cx, |d, cx| {
                            d.picked.category = category;
                            cx.notify();
                        })
                        .ok();
                    },
                )),
        ]
    }

    /// A button that lists `choices` and puts the one picked in place.
    fn choice<T: Copy + PartialEq + 'static>(
        id: &'static str,
        now: T,
        choices: impl IntoIterator<Item = (T, Text)>,
        put: fn(&mut Picked, T),
        cx: &Context<Self>,
    ) -> AnyElement {
        let mut shown = Text::new(Key::ChannelSlowOff);
        let mut items = Vec::new();
        for (value, text) in choices {
            if value == now {
                shown = text.clone();
            }
            let me = cx.entity().downgrade();
            let item = MenuItem::new(text, move |_, cx| {
                me.update(cx, |d, cx| {
                    put(&mut d.picked, value);
                    cx.notify();
                })
                .ok();
            });
            items.push(item.picked(value == now));
        }
        div()
            .debug_selector(move || id.into())
            .w(px(156.))
            .child(
                Button::new(id, ButtonKind::Secondary, shown)
                    .full_width()
                    .caret()
                    .with_menu(items),
            )
            .into_any_element()
    }

    fn switch(
        id: &'static str,
        on: bool,
        put: fn(&mut Picked, bool),
        cx: &Context<Self>,
    ) -> AnyElement {
        let me = cx.entity().downgrade();
        div()
            .debug_selector(move || id.into())
            .child(Toggle::new(id, on).on_change(move |on, _, cx| {
                me.update(cx, |d, cx| {
                    put(&mut d.picked, on);
                    cx.notify();
                })
                .ok();
            }))
            .into_any_element()
    }

    fn chat(&self, cx: &mut Context<Self>) -> Vec<gpui::Div> {
        let now = self.picked.slow_mode;
        let mut choices = SLOW.to_vec();
        // One set another way keeps its place in the list.
        choices.extend([now, self.row.slow_mode]);
        choices.sort_unstable();
        choices.dedup();
        let choices = choices.into_iter().map(|s| (s, slow_label(s)));
        let slow = Self::choice("edit-slow-mode", now, choices, |p, v| p.slow_mode = v, cx);
        let nsfw = Self::switch("edit-nsfw", self.picked.nsfw, |p, on| p.nsfw = on, cx);
        vec![
            setting(Key::ChannelSlowMode, Key::ChannelSlowModeHint, slow, cx),
            setting(Key::ChannelNsfw, Key::ChannelNsfwHint, nsfw, cx),
        ]
    }

    fn voice(&self, cx: &mut Context<Self>) -> Vec<gpui::Div> {
        let number = |field: &TextField, id: &'static str| {
            div()
                .debug_selector(move || id.into())
                .w(px(92.))
                .child(field.render(id.into()))
                .into_any_element()
        };
        let chat = Self::choice(
            "edit-text-chat",
            self.picked.text_chat,
            TEXT_CHAT.map(|(v, key)| (v, Text::new(key))),
            |p, v| p.text_chat = v,
            cx,
        );
        let mut rows = vec![
            setting(
                Key::ChannelUserLimit,
                Key::ChannelUserLimitHint,
                number(&self.users, "edit-user-limit"),
                cx,
            ),
            setting(
                Key::ChannelVideoLimit,
                Key::ChannelVideoLimitHint,
                number(&self.video, "edit-video-limit"),
                cx,
            ),
            setting(Key::ChannelTextChat, Key::ChannelTextChatHint, chat, cx),
            self.password_row(cx),
        ];
        // A temporary room and the AFK channel cannot be one.
        if !self.row.voice.temporary && !self.row.voice.afk {
            let hub = Self::switch(
                "edit-join-to-create",
                self.picked.join_to_create,
                |p, on| p.join_to_create = on,
                cx,
            );
            rows.push(setting(
                Key::ChannelJoinToCreate,
                Key::ChannelJoinToCreateHint,
                hub,
                cx,
            ));
        }
        rows
    }

    fn password_row(&self, cx: &mut Context<Self>) -> gpui::Div {
        let t = *Theme::of(cx);
        let button = |id: &'static str, text: Key, to: Password| {
            let me = cx.entity().downgrade();
            div().debug_selector(move || id.into()).child(
                Button::new(id, ButtonKind::Secondary, Text::new(text)).on_click(
                    move |window, cx| {
                        (me.update(cx, |d, cx| d.set_password(to, window, cx))).ok();
                    },
                ),
            )
        };
        let locked = self.row.voice.locked;
        let keep = || {
            button(
                "edit-password-keep",
                Key::ChannelPasswordKeep,
                Password::Keep,
            )
        };
        let (hint, controls) = match self.on_password {
            Password::Keep if locked => (
                Key::ChannelPasswordIsSet,
                vec![
                    button(
                        "edit-password-type",
                        Key::ChannelPasswordChange,
                        Password::Type,
                    ),
                    button(
                        "edit-password-remove",
                        Key::ChannelPasswordRemove,
                        Password::Remove,
                    ),
                ],
            ),
            Password::Keep => (
                Key::ChannelPasswordHint,
                vec![button(
                    "edit-password-type",
                    Key::ChannelPasswordSet,
                    Password::Type,
                )],
            ),
            Password::Type => (Key::ChannelPasswordTyping, vec![keep()]),
            Password::Remove => (Key::ChannelPasswordGone, vec![keep()]),
        };
        let controls = div().flex().gap(t.space.s2).children(controls);
        let row = setting(
            Key::ChannelPasswordLabel,
            hint,
            controls.into_any_element(),
            cx,
        );
        let typing = self.on_password == Password::Type;
        div().child(row).when(typing, |d| {
            let field = self.password.render_password("edit-password-field".into());
            d.child(div().mt(t.space.s2).child(field))
        })
    }
}

/// A setting: its name and what it does, with the control at the right.
fn setting(name: Key, hint: Key, control: AnyElement, cx: &App) -> gpui::Div {
    let t = Theme::of(cx);
    div()
        .flex()
        .items_center()
        .gap(t.space.s4)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .text_size(t.text.md)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(t.colors.header_primary)
                        .child(Text::new(name).resolve()),
                )
                .child(
                    div()
                        .text_size(t.text.sm)
                        .text_color(t.colors.text_muted)
                        .child(Text::new(hint).resolve()),
                ),
        )
        .child(div().flex_none().child(control))
}

impl Render for EditChannel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let (rows, lines) = match self.part {
            Part::General => (self.general(cx), false),
            Part::Chat => (self.chat(cx), true),
            Part::Voice => (self.voice(cx), true),
            Part::Forum => {
                let view = self.forum.as_ref().map(|f| f.view.clone());
                (vec![div().children(view)], false)
            }
        };
        let rows = rows.into_iter().enumerate().map(|(i, row)| {
            row.when(lines && i > 0, |d| {
                d.pt(t.space.s3).border_t_1().border_color(c.border)
            })
        });
        let (shut, cancel, save) = (
            cx.entity().downgrade(),
            cx.entity().downgrade(),
            cx.entity().downgrade(),
        );
        div()
            .debug_selector(|| "edit-channel".into())
            .track_focus(&self.focus)
            .w(px(660.))
            .max_w_full()
            .rounded(t.radius.lg)
            .bg(c.bg_primary)
            .border_1()
            .border_color(c.border)
            .child(
                div()
                    .px(t.space.s5)
                    .py(t.space.s3)
                    .flex()
                    .items_center()
                    .gap(t.space.s2)
                    .border_b_1()
                    .border_color(c.border)
                    .text_size(t.text.xl)
                    .text_color(c.text_muted)
                    .child(glyph(&self.row).draw(16., &Ground::new(c.bg_primary), cx))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::BOLD)
                            .text_color(c.header_primary)
                            .child(SharedString::from(self.row.name.to_string())),
                    )
                    .child(
                        Button::icon(
                            "edit-channel-close",
                            IconName::X,
                            Text::new(Key::AccountSecurityClose),
                        )
                        .small()
                        .on_click(move |window, cx| {
                            shut.update(cx, |d, cx| d.leave(window, cx)).ok();
                        }),
                    ),
            )
            .child(
                div().min_h(px(310.)).flex().child(self.parts(cx)).child(
                    div()
                        .id("edit-channel-body")
                        .flex_1()
                        .min_w_0()
                        .max_h(window.viewport_size().height - px(190.))
                        .overflow_y_scroll()
                        .p(t.space.s5)
                        .flex()
                        .flex_col()
                        .gap(if lines { t.space.s3 } else { t.space.s4 })
                        .children(rows)
                        .with_bar(Bar::Page),
                ),
            )
            .child(
                div()
                    .border_t_1()
                    .border_color(c.border)
                    .when_some(self.error.clone(), |d, e| {
                        d.child(
                            error_line(&t, "edit-channel-error", e)
                                .px(t.space.s6)
                                .pb(t.space.s2),
                        )
                    })
                    .child(
                        buttons(
                            &t,
                            "edit-channel",
                            Text::new(Key::ChannelSave),
                            true,
                            self.busy,
                            move |window, cx| {
                                cancel.update(cx, |d, cx| d.leave(window, cx)).ok();
                            },
                            move |window, cx| {
                                save.update(cx, |d, cx| d.submit(window, cx)).ok();
                            },
                        )
                        .m_0()
                        .rounded_b(t.radius.lg),
                    ),
            )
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
