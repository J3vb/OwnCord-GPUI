//! The message actions screens: the hover bar and message menu (UI-25),
//! the reply bar (UI-26), edit in place and the delete dialog (UI-28). The rules for who
//! may do what are core's (`affordances`); the server decides again.

use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, App, ClipboardItem, Context, ElementId, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, WeakEntity, Window, div, px,
};
use owncord_client::types::{
    ActionOutcome, Affordances, Byline, ChannelId, MAX_MESSAGE_CHARS, MessageAction, MessageId,
    MessageRow, ReplyTo, SessionId, WindowKey, affordances, message_too_long,
};
use owncord_ui::components::{HoverBar, HoverButton};
use owncord_ui::kit::{ButtonKind, IconName, MenuItem};
use owncord_ui::{
    ComposerEditor, ComposerEvent, ConfirmDialog, Key, MenuKey, MessageList, Text, Theme,
};
use owncord_viewmodel::autocomplete::{PickedMention, apply_picked_mentions, readable_mentions};

use super::reaction_picker::MAX_DISTINCT_REACTIONS;
use super::shell::ServerShell;

/// How many quick reactions the hover bar shows (the newest picks, padded
/// with the current client's fixed ones).
pub(crate) const QUICK_REACTIONS: usize = 3;

/// The reply being written (the bar above the composer).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Replying {
    /// The message replied to.
    pub message: MessageId,
    /// Its author's name.
    pub name: SharedString,
    /// Mention its author (the @ ON / OFF toggle).
    pub ping: bool,
    /// Its author can be mentioned: another member, not the viewer, a
    /// webhook or an imported name. Without it the bar has no toggle.
    pub mentionable: bool,
}

/// The message being edited in place (UI-28).
pub(crate) struct Editing {
    /// The row as it was when the edit began.
    row: Arc<MessageRow>,
    field: ComposerEditor,
    /// The mentions shown by name, turned back into ids when saved.
    picks: Vec<PickedMention>,
    /// The line under the field (too long, or not taken by the server).
    error: Option<Text>,
    _events: Subscription,
}

impl Editing {
    /// The message edited.
    pub(crate) fn message(&self) -> Option<MessageId> {
        self.row.server_id()
    }

    /// Whether an input method is composing in the field.
    pub(crate) fn composing(&self, cx: &App) -> bool {
        self.field.is_composing(cx)
    }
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
        // A thread has no verdicts of its own: its parent's hold in it.
        let threads = m.threads.read(cx);
        let authority = threads
            .get(open.session, row.channel)
            .map_or(row.channel, |t| t.parent);
        let channel = m.tree.read(cx).channel(authority).cloned();
        let mut gates = affordances(row, channel.as_deref(), me);
        // Only a DM lets everyone pin; a channel nobody knows does not.
        gates.pin &= channel.is_some() || m.direct.read(cx).is_dm(open.session, row.channel);
        // Replies and edits are written in the main pane.
        let main = row.channel == open.channel;
        gates.reply &= main;
        gates.edit &= main;
        gates.create_thread &= main && m.threads_enabled(open.session);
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
        let me = self
            .session(cx)
            .and_then(|s| self.models.read(cx).servers.read(cx).user(s));
        let mentionable = row.byline == Byline::Member && Some(row.author) != me;
        self.replying = Some(Replying {
            message,
            name: row.author_name.to_string().into(),
            ping: mentionable,
            mentionable,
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
        if let Some(r) = self.replying.as_mut().filter(|r| r.mentionable) {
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

    /// The message being edited, if any.
    pub fn editing(&self) -> Option<MessageId> {
        self.editing.as_ref().and_then(Editing::message)
    }

    /// The edit field, while a message is edited (tests).
    pub fn edit_field(&self) -> Option<&ComposerEditor> {
        self.editing.as_ref().map(|e| &e.field)
    }

    /// Opens the edit field in place of `row`'s text, holding its text with
    /// mentions by name, with the focus (Edit, or Up in an empty composer).
    pub fn start_edit(
        &mut self,
        row: &Arc<MessageRow>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_edit(row, &row.content, window, cx);
    }

    fn open_edit(
        &mut self,
        row: &Arc<MessageRow>,
        content: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if row.server_id().is_none() {
            return;
        }
        let old = self.editing.take().map(|e| e.row.key);
        let field = ComposerEditor::new(Text::new(Key::EditLabel), window, cx);
        field.focus(window, cx);
        let (shown, picks) = {
            let names = self.names.borrow();
            readable_mentions(content, |token| names.token_name(token))
        };
        field.insert(&shown, window, cx);
        let events = field.subscribe(window, cx, |this, ev, window, cx| match ev {
            ComposerEvent::Submit => this.save_edit(window, cx),
            ComposerEvent::Changed => {
                if let Some(e) = this.editing.as_mut() {
                    e.error = None;
                }
                this.remeasure_edited(cx);
            }
        });
        self.editing = Some(Editing {
            row: Arc::clone(row),
            field,
            picks,
            error: None,
            _events: events,
        });
        if let Some(key) = old {
            self.remeasure_row(key, cx);
        }
        self.remeasure_edited(cx);
        // Up may pick a row above the fold: the field must be on screen.
        let key = row.key;
        if let Some(open) = self.open.as_ref() {
            open.list
                .update(cx, |l: &mut MessageList, cx| l.reveal_key(key, cx));
        }
        cx.notify();
    }

    /// Closes the edit field without saving (Escape, the cancel link); the
    /// composer takes the focus back.
    pub fn cancel_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(e) = self.editing.take() {
            self.remeasure_row(e.row.key, cx);
            self.composer.focus(window, cx);
            cx.notify();
        }
    }

    /// Saves the edit (Enter, the save link). Blank text asks to delete the
    /// message instead; text over the limit stays with a note; unchanged
    /// text just closes the field.
    pub fn save_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(e) = self.editing.as_mut() else {
            return;
        };
        if e.field.is_composing(cx) {
            e.field.end_composition(window, cx);
            return;
        }
        let typed = e.field.value(cx);
        let mut text = apply_picked_mentions(typed.trim(), &e.picks);
        // An untouched text is not an edit, shortcodes in it or not.
        if text != *e.row.content
            && let Some(open) = self.open.as_ref()
        {
            let typed = self.models.read(cx).with_emoji(open.session, typed.trim());
            text = apply_picked_mentions(&typed, &e.picks);
        }
        if message_too_long(&text) {
            e.error = Some(Text::new(Key::EditTooLong).arg("max", MAX_MESSAGE_CHARS.to_string()));
            self.remeasure_edited(cx);
            cx.notify();
            return;
        }
        let row = Arc::clone(&e.row);
        self.cancel_edit(window, cx);
        let Some(message) = row.server_id() else {
            return;
        };
        if text.is_empty() {
            self.ask_delete(&row, window, cx);
        } else if text != *row.content {
            self.send_edit(row, message, text, window, cx);
        }
    }

    /// Sends an edit. When the server does not take it, the field opens
    /// again with the text, unless the reader has moved on (another
    /// channel, another edit, the message is gone).
    fn send_edit(
        &mut self,
        row: Arc<MessageRow>,
        message: MessageId,
        content: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(open) = self.open.as_ref() else {
            return;
        };
        let place = (open.session, open.channel);
        let answer = self.chat.message_action(
            open.session,
            row.channel,
            message,
            MessageAction::Edit {
                content: content.clone(),
            },
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            let failed = matches!(
                answer.await,
                Some(ActionOutcome::Refused(_) | ActionOutcome::NotSent)
            );
            if !failed {
                return;
            }
            let done = this.update_in(cx, |s, window, cx| {
                let here = s.open.as_ref().is_some_and(|o| {
                    (o.session, o.channel) == place
                        && o.list
                            .read(cx)
                            .window()
                            .read(cx)
                            .row_by_id(message)
                            .is_some()
                });
                if !here || s.editing.is_some() {
                    return;
                }
                // Text being written keeps the focus.
                let writing = !s.composer.value(cx).is_empty();
                s.open_edit(&row, &content, window, cx);
                if let Some(e) = s.editing.as_mut() {
                    e.error = Some(Text::new(Key::EditFailed));
                }
                if writing {
                    s.composer.focus(window, cx);
                }
                s.remeasure_edited(cx);
                cx.notify();
            });
            drop(done);
        })
        .detach();
    }

    /// Up in the empty main composer: edits the viewer's newest message
    /// that can be edited. Returns whether it began an edit.
    pub(crate) fn edit_last(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.editing.is_some()
            || !self.composer.is_focused(window, cx)
            || self.composer.is_composing(cx)
            || !self.composer.value(cx).is_empty()
        {
            return false;
        }
        let Some(open) = self.open.as_ref() else {
            return false;
        };
        let window_rows = open.list.read(cx).window().clone();
        let last = window_rows
            .read(cx)
            .rows()
            .iter()
            .rev()
            .find(|r| self.affordances_for(&r.row, cx).edit)
            .map(|r| Arc::clone(&r.row));
        match last {
            Some(row) => {
                self.start_edit(&row, window, cx);
                true
            }
            None => false,
        }
    }

    /// The starter rows of the open channel draw a thread chip (UI-31)
    /// whose lines follow the thread set: measure them again.
    pub(crate) fn remeasure_thread_starters(&mut self, cx: &mut Context<Self>) {
        let Some(open) = self.open.as_ref() else {
            return;
        };
        let keys: Vec<_> = self
            .models
            .read(cx)
            .open_window(WindowKey(open.channel))
            .map(|w| {
                w.read(cx)
                    .rows()
                    .iter()
                    .filter(|r| r.row.thread.is_some())
                    .map(|r| r.row.key)
                    .collect()
            })
            .unwrap_or_default();
        let list = open.list.clone();
        list.update(cx, |l: &mut MessageList, cx| {
            for key in keys {
                l.remeasure_key(key, cx);
            }
        });
    }

    /// The right-click menu of the main pane's `row` (UI-25).
    pub fn message_menu(
        &self,
        shell: &WeakEntity<Self>,
        row: &Arc<MessageRow>,
        cx: &App,
    ) -> Vec<MenuItem> {
        let gates = self.affordances_for(row, cx);
        if row.is_server_row() {
            server_row_menu(row, gates, shell)
        } else {
            menu_items(row, gates, shell)
        }
    }

    /// Opens the Create Thread dialog for `row` (UI-31).
    pub fn open_create_thread(
        &mut self,
        row: &MessageRow,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = self.open.as_ref().map(|o| o.session) else {
            return;
        };
        let me = cx.entity().downgrade();
        drop(super::create_thread::CreateThreadDialog::open(
            self, me, session, row, window, cx,
        ));
    }

    /// Opens the thread started on `message` once the thread set has it:
    /// the answer to a create can come before the thread itself.
    pub(crate) fn open_started_thread(
        &mut self,
        session: SessionId,
        channel: ChannelId,
        message: MessageId,
        cx: &mut Context<Self>,
    ) {
        self.pending_thread = Some((session, channel, message));
        self.open_pending_thread(cx);
    }

    /// Opens the thread waited for, if it has arrived; drops the wait when
    /// its channel is no longer shown.
    pub(crate) fn open_pending_thread(&mut self, cx: &mut Context<Self>) {
        let Some((session, channel, message)) = self.pending_thread else {
            return;
        };
        if self.open.as_ref().map(|o| (o.session, o.channel)) != Some((session, channel)) {
            self.pending_thread = None;
            return;
        }
        let m = self.models.read(cx);
        let Some(thread) = m
            .threads
            .read(cx)
            .of_starter(session, message)
            .map(|t| t.id)
        else {
            return;
        };
        self.pending_thread = None;
        let navigator = m.navigator.clone();
        navigator.update(cx, |n, cx| {
            if n.open_thread(thread) {
                cx.notify();
            }
        });
    }

    fn remeasure_edited(&mut self, cx: &mut Context<Self>) {
        if let Some(key) = self.editing.as_ref().map(|e| e.row.key) {
            self.remeasure_row(key, cx);
        }
    }

    fn remeasure_row(&mut self, key: owncord_client::types::MessageKey, cx: &mut Context<Self>) {
        if let Some(open) = self.open.as_ref() {
            open.list
                .update(cx, |l: &mut MessageList, cx| l.remeasure_key(key, cx));
        }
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

    pub(super) fn act(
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
            .message_action(open.session, channel, message, action, cx)
            .detach();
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
        // A server row's text is the server's fallback sentence, never
        // shown: its dialog has no preview line.
        let preview = (!row.is_server_row()).then(|| {
            Text::new(Key::DeletePreview)
                .arg("author", row.author_name.to_string())
                .arg(
                    "text",
                    super::messages::plain_text(&row.content, &self.names.borrow()),
                )
        });
        let body = std::iter::once(Text::new(Key::DeleteBody))
            .chain(preview)
            .chain(std::iter::once(Text::new(Key::DeleteShiftTip)))
            .collect();
        ConfirmDialog::ask(
            &self.overlay,
            "delete-message",
            Text::new(Key::DeleteTitle),
            body,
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

/// The link that names a message; pasted in a chat of its server it opens
/// the message.
fn message_link(channel: ChannelId, message: MessageId) -> String {
    format!("owncord://message/{}/{}", channel.get(), message.get())
}

/// Copy Link and Open Link, first in the menu of a right-clicked link. Open
/// Link stays out where a click on the link does nothing yet.
pub(super) fn link_items(link: super::messages::PressedLink) -> Vec<MenuItem> {
    let url = link.url;
    let copy = MenuItem::new(Text::new(Key::MenuCopyWebLink), move |_, cx| {
        cx.write_to_clipboard(ClipboardItem::new_string(url.clone()));
    })
    .icon(IconName::Link);
    let open = link.opens.map(|url| {
        MenuItem::new(Text::new(Key::MenuOpenLink), move |_, cx| cx.open_url(&url))
            .icon(IconName::ExternalLink)
    });
    std::iter::once(copy)
        .chain(open)
        .chain(std::iter::once(MenuItem::separator()))
        .collect()
}

/// The message menu for `row` (right click or More): today's order, with
/// only what works and what the viewer may do.
pub(crate) fn menu_items(
    row: &Arc<MessageRow>,
    gates: Affordances,
    shell: &WeakEntity<ServerShell>,
) -> Vec<MenuItem> {
    let mut items = Vec::new();
    if let Some(message) = row.server_id().filter(|_| gates.react) {
        let (shell, channel) = (shell.clone(), row.channel);
        items.push(
            MenuItem::new(Text::new(Key::MenuAddReaction), move |window, cx| {
                drop(shell.update(cx, |s, cx| {
                    s.open_reaction_picker(channel, message, window, cx);
                }));
            })
            .icon(IconName::FaceSlightlySmilingPlus),
        );
    }
    if gates.reply {
        let (shell, row) = (shell.clone(), Arc::clone(row));
        items.push(
            MenuItem::new(Text::new(Key::ActionReply), move |window, cx| {
                drop(shell.update(cx, |s, cx| s.start_reply(&row, window, cx)));
            })
            .icon(IconName::Reply)
            .key(MenuKey::Letter('R')),
        );
    }
    if gates.edit {
        let (shell, row) = (shell.clone(), Arc::clone(row));
        items.push(
            MenuItem::new(Text::new(Key::MenuEdit), move |window, cx| {
                drop(shell.update(cx, |s, cx| s.start_edit(&row, window, cx)));
            })
            .icon(IconName::Pencil),
        );
    }
    if gates.create_thread {
        let (shell, row) = (shell.clone(), Arc::clone(row));
        items.push(
            MenuItem::new(Text::new(Key::MenuCreateThread), move |window, cx| {
                drop(shell.update(cx, |s, cx| s.open_create_thread(&row, window, cx)));
            })
            .icon(IconName::MessagesSquare)
            .key(MenuKey::Letter('T')),
        );
    }
    let copy = (!row.content.is_empty()).then(|| {
        let text = row.content.to_string();
        MenuItem::new(Text::new(Key::MenuCopyText), move |_, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
        })
        .icon(IconName::Copy)
    });
    let pin = row.server_id().filter(|_| gates.pin).map(|message| {
        let (shell, pinned, channel) = (shell.clone(), row.pinned, row.channel);
        let (icon, label) = if pinned {
            (IconName::PinOff, Key::MenuUnpin)
        } else {
            (IconName::Pin, Key::MenuPin)
        };
        MenuItem::new(Text::new(label), move |_, cx| {
            drop(shell.update(cx, |s, cx| s.set_pinned(channel, message, !pinned, cx)));
        })
        .icon(icon)
        .key(MenuKey::Letter('P'))
    });
    let unread = row
        .server_id()
        .filter(|_| gates.mark_unread)
        .map(|message| {
            let (shell, channel) = (shell.clone(), row.channel);
            MenuItem::new(Text::new(Key::MenuMarkUnread), move |_, cx| {
                drop(shell.update(cx, |s, cx| {
                    s.act(channel, message, MessageAction::MarkUnread, cx);
                }));
            })
            .icon(IconName::Mail)
            .key(MenuKey::Letter('U'))
        });
    let link = row.server_id().map(|message| {
        let link = message_link(row.channel, message);
        MenuItem::new(Text::new(Key::MenuCopyLink), move |_, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(link.clone()));
        })
        .icon(IconName::Link)
    });
    if copy.is_some() || pin.is_some() || link.is_some() {
        if !items.is_empty() {
            items.push(MenuItem::separator());
        }
        items.extend(copy);
        items.extend(pin);
        items.extend(unread);
        items.extend(link);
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
            .icon(IconName::Trash)
            .key(MenuKey::Delete)
            .danger(),
        );
    }
    items
}

/// The menu of a server-written row (a pin line, a welcome): Delete only,
/// where the viewer may delete it.
pub(crate) fn server_row_menu(
    row: &Arc<MessageRow>,
    gates: Affordances,
    shell: &WeakEntity<ServerShell>,
) -> Vec<MenuItem> {
    if !gates.delete {
        return Vec::new();
    }
    let (shell, row) = (shell.clone(), Arc::clone(row));
    vec![
        MenuItem::new(Text::new(Key::MenuDelete), move |window, cx| {
            drop(shell.update(cx, |s, cx| s.ask_delete(&row, window, cx)));
        })
        .icon(IconName::Trash)
        .key(MenuKey::Delete)
        .danger(),
    ]
}

/// The hover bar of `row` (UI-25): quick reactions, Edit (own messages)
/// or Reply (others'), Pin, Delete and More. `None` when the row offers nothing.
pub(crate) fn hover_bar(
    row: &Arc<MessageRow>,
    ix: usize,
    gates: Affordances,
    shell: &WeakEntity<ServerShell>,
    quick: &[(Arc<str>, Option<owncord_ui::EmojiPicture>)],
) -> Option<HoverBar> {
    let message = row.server_id()?;
    let channel = row.channel;
    let id = |name: &str| ElementId::NamedInteger(name.to_string().into(), ix as u64);
    let mut buttons = Vec::new();
    if gates.react {
        let full = row.reactions.len() >= MAX_DISTINCT_REACTIONS;
        for (n, (emoji, picture)) in quick.iter().enumerate() {
            let on = row.reactions.iter().find(|r| r.emoji == *emoji);
            // A new emoji on a message at the cap is left out.
            if full && on.is_none() {
                continue;
            }
            let mine = on.is_some_and(|r| r.me);
            let (shell, emoji) = (shell.clone(), Arc::clone(emoji));
            buttons.push(HoverButton::emoji(
                id(&format!("quick-{n}")),
                SharedString::from(Arc::clone(&emoji)),
                picture.clone(),
                Text::new(Key::ActionReactWith).arg("name", emoji.to_string()),
                move |_, cx| {
                    drop(shell.update(cx, |s, cx| {
                        s.toggle_reaction(channel, message, emoji.to_string(), mine, cx);
                    }));
                },
            ));
        }
        let shell = shell.clone();
        buttons.push(HoverButton::icon(
            id("react"),
            IconName::FaceSlightlySmilingPlus,
            Text::new(Key::ActionReact),
            move |window, cx| {
                drop(shell.update(cx, |s, cx| {
                    s.open_reaction_picker(channel, message, window, cx);
                }));
            },
        ));
    }
    if gates.edit {
        let (shell, row) = (shell.clone(), Arc::clone(row));
        buttons.push(HoverButton::icon(
            id("edit"),
            IconName::Pencil,
            Text::new(Key::ActionEdit),
            move |window, cx| {
                drop(shell.update(cx, |s, cx| s.start_edit(&row, window, cx)));
            },
        ));
    } else if gates.reply {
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
    Some(HoverBar::new(buttons).more(id("more"), menu))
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
    let toggle = r.mentionable.then(|| {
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
    });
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
            .children(toggle)
            .child(close)
            .into_any_element(),
    )
}

/// The edit field in place of `row`'s text while it is edited (UI-28):
/// the field, then "escape to cancel • enter to save" with both as links,
/// then the too-long note. `None` when `row` is not the one edited.
pub(crate) fn edit_view(
    shell: &ServerShell,
    row: &MessageRow,
    weak: &WeakEntity<ServerShell>,
    cx: &App,
) -> Option<AnyElement> {
    let e = shell.editing.as_ref()?;
    if e.row.key != row.key {
        return None;
    }
    let t = *Theme::of(cx);
    let c = t.colors;
    let link = |id: &'static str, key: Key, save: bool| {
        let weak = weak.clone();
        div()
            .debug_selector(move || id.into())
            .id(id)
            .cursor_pointer()
            .text_color(c.text_link)
            .hover(|s| s.underline())
            .on_click(move |_, window, cx| {
                drop(weak.update(cx, |s, cx| {
                    if save {
                        s.save_edit(window, cx);
                    } else {
                        s.cancel_edit(window, cx);
                    }
                }));
            })
            .child(Text::new(key).resolve())
    };
    let words = |key: Key| div().child(Text::new(key).resolve());
    let hint = div()
        .flex()
        .flex_wrap()
        .gap(px(4.))
        .text_size(t.text.xs)
        .text_color(c.text_muted)
        .child(words(Key::EditEscapeTo))
        .child(link("edit-cancel", Key::EditCancel, false))
        .child(words(Key::EditSeparator))
        .child(words(Key::EditEnterTo))
        .child(link("edit-save", Key::EditSave, true));
    let error = e.error.as_ref().map(|text| {
        div()
            .debug_selector(|| "edit-error".into())
            .text_size(t.text.xs)
            .text_color(c.text_danger)
            .child(text.resolve())
    });
    Some(
        div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .py(px(2.))
            .child(
                div()
                    .debug_selector(|| "edit-field".into())
                    .px(t.space.s3)
                    .py(t.space.s2)
                    .rounded(t.radius.lg)
                    .bg(c.bg_input)
                    .child(e.field.render("edit-field".into())),
            )
            .child(hint)
            .children(error)
            .into_any_element(),
    )
}
