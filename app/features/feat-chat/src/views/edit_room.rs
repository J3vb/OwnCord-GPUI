//! "Edit Room" (UI-114): the owner of a temporary voice room changes its
//! name and its user limit. Everything else about the room follows the
//! channel it was made from. Ported from J3vb/OwnCord (AGPL-3.0):
//! `Client/src/features/channels/editRoomDialog.ts`.

use gpui::{
    AnyWindowHandle, App, AppContext as _, Context, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, Styled as _, Window, div, prelude::FluentBuilder as _,
};
use owncord_client::types::{ChannelId, ChannelOp};
use owncord_ui::dialog::{buttons, card, closable_title, close_later, error_line, tell_if_closed};
use owncord_ui::kit::{IconName, MenuItem};
use owncord_ui::{FieldEvent, Key, Text, TextField, Theme};

use super::channel_fields::{MAX_NAME_CHARS, MAX_USERS, label, limit};
use super::channel_menu::MenuSource;
use super::refused::{channel_change, keep_changed};

impl MenuSource {
    /// "Edit Room" for the user's own temporary room `channel`.
    pub(super) fn edit_room_item(&self, channel: ChannelId, cx: &App) -> Option<MenuItem> {
        let m = self.models.read(cx);
        let row = m.channel(self.session, channel)?;
        let me = m.servers.read(cx).user(self.session)?;
        if !row.voice.temporary || row.voice.owner != Some(me) {
            return None;
        }
        let source = self.clone();
        let item = MenuItem::new(Text::new(Key::RoomEdit), move |window, cx| {
            EditRoom::open(&source, channel, window, cx);
        });
        Some(item.icon(IconName::Pencil))
    }
}

/// The dialog.
struct EditRoom {
    source: MenuSource,
    window: AnyWindowHandle,
    channel: ChannelId,
    /// The room as the dialog opened on it.
    was: (String, u32),
    name: TextField,
    users: TextField,
    error: Option<Text>,
    busy: bool,
    _subs: Vec<gpui::Subscription>,
}

impl EditRoom {
    fn open(source: &MenuSource, channel: ChannelId, window: &mut Window, cx: &mut App) {
        let m = source.models.read(cx);
        let Some(row) = m.channel(source.session, channel) else {
            return;
        };
        let was = (row.name.to_string(), row.voice.max_users);
        let tree = m.shown_tree().clone();
        let name = TextField::new(Text::new(Key::ChannelName), false, window, cx);
        let users = TextField::new(Text::new(Key::ChannelUserLimit), false, window, cx);
        name.set_value(was.0.clone(), window, cx);
        users.set_value(was.1.to_string(), window, cx);
        let handle = window.window_handle();
        let dialog = cx.new(|cx| {
            let on = |this: &mut Self, ev, _: &mut Window, cx: &mut Context<Self>| match ev {
                FieldEvent::Submit => this.submit(cx),
                FieldEvent::Changed => {
                    let typed = (this.name.value(cx), this.users.value(cx));
                    let changed = *typed.0 != *this.was.0 || *typed.1 != this.was.1.to_string();
                    keep_changed(&this.source.overlay, changed, cx);
                    cx.notify();
                }
            };
            let subs = vec![
                name.subscribe(window, cx, on),
                users.subscribe(window, cx, on),
                // An empty room goes on its own.
                cx.observe(&tree, |this: &mut Self, _, cx| {
                    let m = this.source.models.read(cx);
                    if m.channel(this.source.session, this.channel).is_none() {
                        this.close(cx);
                    }
                }),
            ];
            Self {
                source: source.clone(),
                window: handle,
                channel,
                was,
                name,
                users,
                error: None,
                busy: false,
                _subs: subs,
            }
        });
        source.show(&dialog, window, cx);
        dialog.read(cx).name.clone().focus_all(window, cx);
    }

    fn close(&self, cx: &mut Context<Self>) {
        close_later(&self.source.overlay, cx.entity_id(), self.window, cx);
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        cx.notify();
        let name = self.name.value(cx).trim().to_owned();
        if name.is_empty() {
            self.error = Some(Text::new(Key::ChannelNameRequired));
            return;
        }
        if name.chars().count() > MAX_NAME_CHARS {
            let most = MAX_NAME_CHARS.to_string();
            self.error = Some(Text::new(Key::CategoryNameTooLong).arg("max", most));
            return;
        }
        let Some(users) = limit(&self.users.value(cx), MAX_USERS) else {
            let most = MAX_USERS.to_string();
            self.error = Some(Text::new(Key::ChannelLimitRange).arg("max", most));
            return;
        };
        self.error = None;
        let op = ChannelOp::EditRoom {
            channel: self.channel,
            name: (name != self.was.0).then_some(name),
            max_users: (users != self.was.1).then_some(users),
        };
        if matches!(
            op,
            ChannelOp::EditRoom {
                name: None,
                max_users: None,
                ..
            }
        ) {
            self.close(cx);
            return;
        }
        self.busy = true;
        let answer = (self.source.chat).manage_channels(self.source.session, op, cx);
        cx.spawn(async move |me, cx| {
            let why = |e| Text::new(channel_change(e, Key::RoomUpdateFailed));
            let why = answer.await.err().map(why);
            let told = me.update(cx, |d, cx| {
                d.busy = false;
                d.error.clone_from(&why);
                if d.error.is_none() {
                    d.close(cx);
                }
                cx.notify();
            });
            cx.update(|cx| tell_if_closed(&told, why, cx));
        })
        .detach();
    }
}

impl Render for EditRoom {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *Theme::of(cx);
        let count = self.name.value(cx).trim().chars().count();
        let (shut, cancel, save) = (
            cx.entity().downgrade(),
            cx.entity().downgrade(),
            cx.entity().downgrade(),
        );
        let title = Text::new(Key::RoomEditTitle);
        let head = closable_title(&t, title, "edit-room-close", move |_, cx| {
            shut.update(cx, |d, cx| d.close(cx)).ok();
        });
        card(&t)
            .child(head)
            .debug_selector(|| "edit-room".into())
            .child(label(&t, Key::ChannelName, Some((count, MAX_NAME_CHARS))))
            .child(
                div()
                    .mb(t.space.s4)
                    .child(self.name.render("edit-room-name".into())),
            )
            .child(
                label(&t, Key::ChannelUserLimit, None).child(
                    div()
                        .font_weight(gpui::FontWeight::NORMAL)
                        .child(Text::new(Key::ChannelUserLimitHint).resolve()),
                ),
            )
            .child(
                div()
                    .debug_selector(|| "edit-room-users".into())
                    .child(self.users.render("edit-room-users".into())),
            )
            .when_some(self.error.clone(), |d, e| {
                d.child(error_line(&t, "edit-room-error", e))
            })
            .child(buttons(
                &t,
                "edit-room",
                Text::new(Key::ChannelSave.or_busy(self.busy, Key::BusySaving)),
                true,
                self.busy,
                move |_, cx| {
                    cancel.update(cx, |d, cx| d.close(cx)).ok();
                },
                move |_, cx| {
                    save.update(cx, |d, cx| d.submit(cx)).ok();
                },
            ))
    }
}
