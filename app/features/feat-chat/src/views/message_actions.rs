//! The message actions screens: the hover bar and message menu (UI-25),
//! the reply bar (UI-26) and the delete dialog (UI-28). The rules for who
//! may do what are core's (`affordances`); the server decides again.

use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, App, ClipboardItem, Context, ElementId, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    WeakEntity, Window, div, px,
};
use owncord_client::types::{
    Affordances, ChannelId, MessageAction, MessageId, MessageRow, ReplyTo, affordances,
};
use owncord_ui::components::{HoverBar, HoverButton, first_line};
use owncord_ui::kit::{ButtonKind, IconName, MenuItem};
use owncord_ui::{ConfirmDialog, Key, Text, Theme};

use super::shell::ServerShell;

/// The quick reactions: the current client's fixed picks, used until the
/// picker keeps recent ones.
pub(crate) const QUICK_REACTIONS: [&str; 3] = ["\u{1F44D}", "\u{2764}\u{FE0F}", "\u{1F602}"];

/// The reply being written (the bar above the composer).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Replying {
    /// The message replied to.
    pub message: MessageId,
    /// Its author's name.
    pub name: SharedString,
    /// Mention its author (the @ ON / OFF toggle).
    pub ping: bool,
}

impl ServerShell {
    /// What the viewer may do with `row` in its own channel. A reply is
    /// written in the main composer, so rows outside the main pane's
    /// channel (a DM popup's) offer none.
    pub fn affordances_for(&self, row: &MessageRow, cx: &App) -> Affordances {
        let Some(open) = self.open.as_ref() else {
            return Affordances::default();
        };
        let m = self.models.read(cx);
        let Some(me) = m.servers.read(cx).user(open.session) else {
            return Affordances::default();
        };
        let channel = m.tree.read(cx).channel(row.channel).cloned();
        let mut gates = affordances(row, channel.as_deref(), me);
        gates.reply &= row.channel == open.channel;
        gates
    }

    /// The reply being written, if any.
    pub fn replying(&self) -> Option<&Replying> {
        self.replying.as_ref()
    }

    /// Starts a reply to `row` (Reply): the bar shows above the composer,
    /// which takes the focus.
    pub fn start_reply(&mut self, row: &MessageRow, window: &mut Window, cx: &mut Context<Self>) {
        let Some(message) = row.server_id() else {
            return;
        };
        self.replying = Some(Replying {
            message,
            name: row.author_name.to_string().into(),
            ping: true,
        });
        self.composer.focus(window, cx);
        cx.notify();
    }

    /// Drops the reply (the bar's close button, Escape).
    pub fn cancel_reply(&mut self, cx: &mut Context<Self>) {
        if self.replying.take().is_some() {
            cx.notify();
        }
    }

    /// Turns the reply's mention of the author on or off. The composer
    /// keeps the focus (G-421: a click on a part that takes none blurs it).
    pub fn toggle_reply_ping(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(r) = self.replying.as_mut() {
            r.ping = !r.ping;
            cx.notify();
        }
        self.composer.focus(window, cx);
    }

    /// The reply target to send with, if any.
    pub(crate) fn reply_target(&self) -> Option<ReplyTo> {
        self.replying.as_ref().map(|r| ReplyTo {
            id: r.message,
            ping: r.ping,
        })
    }

    /// Pins or unpins `message` in `channel`.
    pub fn set_pinned(
        &mut self,
        channel: ChannelId,
        message: MessageId,
        pinned: bool,
        cx: &mut Context<Self>,
    ) {
        self.act(channel, message, MessageAction::Pin { pinned }, cx);
    }

    /// Deletes `message` in `channel` at once (the dialog's Delete, or
    /// Delete with Shift held).
    pub fn delete_message(
        &mut self,
        channel: ChannelId,
        message: MessageId,
        cx: &mut Context<Self>,
    ) {
        self.act(channel, message, MessageAction::Delete, cx);
    }

    fn act(
        &mut self,
        channel: ChannelId,
        message: MessageId,
        action: MessageAction,
        cx: &mut Context<Self>,
    ) {
        let Some(open) = self.open.as_ref() else {
            return;
        };
        self.chat
            .message_action(open.session, channel, message, action, cx);
    }

    /// Asks before deleting `row` (UI-28): the dialog shows the message,
    /// Cancel has the focus. With Shift held the message goes at once.
    pub fn ask_delete(&mut self, row: &MessageRow, window: &mut Window, cx: &mut Context<Self>) {
        let Some(message) = row.server_id() else {
            return;
        };
        let channel = row.channel;
        if window.modifiers().shift {
            self.delete_message(channel, message, cx);
            return;
        }
        let shell = cx.entity().downgrade();
        let preview = Text::new(Key::DeletePreview)
            .arg("author", row.author_name.to_string())
            .arg("text", first_line(&row.content).to_string());
        ConfirmDialog::ask(
            &self.overlay,
            "delete-message",
            Text::new(Key::DeleteTitle),
            vec![
                Text::new(Key::DeleteBody),
                preview,
                Text::new(Key::DeleteShiftTip),
            ],
            Text::new(Key::ActionDelete),
            ButtonKind::Danger,
            move |_, cx| {
                drop(shell.update(cx, |s, cx| s.delete_message(channel, message, cx)));
            },
            window,
            cx,
        );
    }
}

/// The message menu for `row` (right click or More): today's order, with
/// only what works and what the viewer may do.
pub(crate) fn menu_items(
    row: &Arc<MessageRow>,
    gates: Affordances,
    shell: &WeakEntity<ServerShell>,
) -> Vec<MenuItem> {
    let mut items = Vec::new();
    if gates.reply {
        let (shell, row) = (shell.clone(), Arc::clone(row));
        items.push(MenuItem::new(
            Text::new(Key::ActionReply),
            move |window, cx| {
                drop(shell.update(cx, |s, cx| s.start_reply(&row, window, cx)));
            },
        ));
    }
    let copy = (!row.content.is_empty()).then(|| {
        let text = row.content.to_string();
        MenuItem::new(Text::new(Key::MenuCopyText), move |_, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
        })
    });
    let pin = row.server_id().filter(|_| gates.pin).map(|message| {
        let (shell, pinned, channel) = (shell.clone(), row.pinned, row.channel);
        let label = if pinned { Key::MenuUnpin } else { Key::MenuPin };
        MenuItem::new(Text::new(label), move |_, cx| {
            drop(shell.update(cx, |s, cx| s.set_pinned(channel, message, !pinned, cx)));
        })
    });
    if copy.is_some() || pin.is_some() {
        if !items.is_empty() {
            items.push(MenuItem::separator());
        }
        items.extend(copy);
        items.extend(pin);
    }
    if gates.delete {
        if !items.is_empty() {
            items.push(MenuItem::separator());
        }
        let (shell, row) = (shell.clone(), Arc::clone(row));
        items.push(
            MenuItem::new(Text::new(Key::MenuDelete), move |window, cx| {
                drop(shell.update(cx, |s, cx| s.ask_delete(&row, window, cx)));
            })
            .danger(),
        );
    }
    items
}

/// The hover bar of `row` (UI-25): quick reactions, Reply (others'
/// messages), Pin, Delete and More. `None` when the row offers nothing.
pub(crate) fn hover_bar(
    row: &Arc<MessageRow>,
    ix: usize,
    gates: Affordances,
    shell: &WeakEntity<ServerShell>,
) -> Option<AnyElement> {
    let message = row.server_id()?;
    let channel = row.channel;
    let id = |name: &str| ElementId::NamedInteger(name.to_string().into(), ix as u64);
    let mut buttons = Vec::new();
    if gates.react {
        for (n, emoji) in QUICK_REACTIONS.iter().enumerate() {
            let mine = row.reactions.iter().any(|r| r.me && &*r.emoji == *emoji);
            let shell = shell.clone();
            buttons.push(HoverButton::emoji(
                id(&format!("quick-{n}")),
                (*emoji).into(),
                Text::new(Key::ActionReactWith).arg("name", (*emoji).to_string()),
                move |_, cx| {
                    drop(shell.update(cx, |s, cx| {
                        s.toggle_reaction(channel, message, (*emoji).to_string(), mine, cx);
                    }));
                },
            ));
        }
    }
    let theirs = gates.reply && !gates.edit;
    if theirs {
        let (shell, row) = (shell.clone(), Arc::clone(row));
        buttons.push(HoverButton::icon(
            id("reply"),
            IconName::Reply,
            Text::new(Key::ActionReply),
            move |window, cx| {
                drop(shell.update(cx, |s, cx| s.start_reply(&row, window, cx)));
            },
        ));
    }
    if gates.pin {
        let (shell, pinned) = (shell.clone(), row.pinned);
        let (icon, label) = if pinned {
            (IconName::PinOff, Key::ActionUnpin)
        } else {
            (IconName::Pin, Key::ActionPin)
        };
        buttons.push(HoverButton::icon(
            id("pin"),
            icon,
            Text::new(label),
            move |_, cx| {
                drop(shell.update(cx, |s, cx| s.set_pinned(channel, message, !pinned, cx)));
            },
        ));
    }
    if gates.delete {
        let (shell, row) = (shell.clone(), Arc::clone(row));
        buttons.push(HoverButton::icon(
            id("delete"),
            IconName::Trash,
            Text::new(Key::ActionDelete),
            move |window, cx| {
                drop(shell.update(cx, |s, cx| s.ask_delete(&row, window, cx)));
            },
        ));
    }
    let menu = {
        let (row, shell) = (Arc::clone(row), shell.clone());
        let source: owncord_ui::components::MenuSource =
            Rc::new(move |_| menu_items(&row, gates, &shell));
        source
    };
    if buttons.is_empty() && menu_items(row, gates, shell).is_empty() {
        return None;
    }
    Some(
        HoverBar::new(buttons)
            .more(id("more"), menu)
            .into_any_element(),
    )
}

/// The bar above the composer while a reply is written (UI-26): "Replying
/// to name", the @ ON / OFF toggle and the close button.
pub(crate) fn reply_bar(shell: &ServerShell, cx: &mut Context<ServerShell>) -> Option<AnyElement> {
    let r = shell.replying()?;
    let t = *Theme::of(cx);
    let c = t.colors;
    let me = cx.entity().downgrade();
    let ping_label = if r.ping {
        Key::ReplyPingOn
    } else {
        Key::ReplyPingOff
    };
    let toggle = {
        let me = me.clone();
        div()
            .debug_selector(|| "reply-ping".into())
            .id("reply-ping")
            .px(t.space.s2)
            .rounded(t.radius.sm)
            .cursor_pointer()
            .font_weight(FontWeight::BOLD)
            .text_color(if r.ping { c.accent_text } else { c.text_muted })
            .hover(move |s| s.bg(c.modifier_hover))
            .tooltip(owncord_ui::kit::tooltip(
                Text::new(Key::ReplyPingLabel).resolve(),
            ))
            .on_click(move |_, window, cx| {
                drop(me.update(cx, |s, cx| s.toggle_reply_ping(window, cx)));
            })
            .child(Text::new(ping_label).resolve())
    };
    let close = div().debug_selector(|| "reply-cancel".into()).child(
        owncord_ui::kit::Button::icon("reply-cancel", IconName::X, Text::new(Key::ReplyCancel))
            .small()
            .on_click(move |window, cx| {
                drop(me.update(cx, |s, cx| {
                    s.cancel_reply(cx);
                    s.composer.focus(window, cx);
                }));
            }),
    );
    Some(
        div()
            .debug_selector(|| "reply-bar".into())
            .flex()
            .items_center()
            .gap(t.space.s2)
            .h(px(32.))
            .px(t.space.s3)
            .rounded_t(t.radius.lg)
            .bg(c.bg_secondary)
            .text_size(t.text.sm)
            .text_color(c.text_muted)
            .child(
                div().flex_1().min_w_0().truncate().child(
                    Text::new(Key::ReplyingTo)
                        .arg("username", r.name.to_string())
                        .resolve(),
                ),
            )
            .child(toggle)
            .child(close)
            .into_any_element(),
    )
}
