//! The message actions screens: the hover bar and message menu (UI-25),
//! the reply bar (UI-26), edit in place and the delete dialog (UI-28). The rules for who
//! may do what are core's (`affordances`); the server decides again.

use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, App, ClipboardItem, Context, ElementId, Entity, InteractiveElement as _,
    IntoElement, ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, WeakEntity, Window, div, px,
};
use owncord_client::types::{
    ActionOutcome, Affordances, ChannelId, MAX_MESSAGE_CHARS, MessageAction, MessageId, MessageRow,
    RowState, SessionId, WindowKey, WsErrorCode, affordances, message_too_long,
};
use owncord_ui::components::{HoverBar, HoverButton, MenuSource};
use owncord_ui::kit::{ButtonKind, IconName, MenuItem};
use owncord_ui::{
    ComposerEditor, ComposerEvent, ConfirmDialog, Key, MenuKey, MessageList, MessageListEvent,
    Text, Theme, Toast, ToastKind, toast,
};
use owncord_viewmodel::autocomplete::{
    PickedMention, apply_picked_mentions, named_mentions, readable_mentions,
};
use owncord_viewmodel::now_unix_ms;

use super::message_box::MessageBox;
use super::reaction_picker::MAX_DISTINCT_REACTIONS;
use super::shell::ServerShell;

/// How many quick reactions the hover bar shows (the newest picks, padded
/// with the current client's fixed ones).
pub(crate) const QUICK_REACTIONS: usize = 3;

/// Where a conversation is shown: its message box and its list.
pub(super) struct Shown {
    pub(super) message_box: Entity<MessageBox>,
    pub(super) list: Entity<MessageList>,
}

/// What a row offers, and why some of it does nothing right now: greyed
/// out with the reason, as the current client does.
#[derive(Debug, Clone, Default)]
pub(crate) struct Gates {
    /// What shows. `react` also where the channel takes no reactions.
    pub(crate) can: Affordances,
    /// Why the viewer cannot react now.
    pub(crate) react_off: Option<SharedString>,
    /// Why Delete and Create Thread do nothing now: no connection.
    pub(crate) offline: Option<SharedString>,
}

/// Which action a toast speaks of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Acted {
    Pin(bool),
    Delete,
    React,
    MarkUnread,
    Edit,
}

impl Acted {
    fn of(action: &MessageAction) -> Self {
        match action {
            MessageAction::Edit { .. } => Self::Edit,
            MessageAction::Delete => Self::Delete,
            MessageAction::React { .. } => Self::React,
            MessageAction::Pin { pinned } => Self::Pin(*pinned),
            MessageAction::MarkUnread => Self::MarkUnread,
        }
    }
}

/// What to say about an action that ended with `outcome`, if anything: what
/// the row shows by itself needs no words. A reaction without an answer
/// says nothing either: the row is read again.
fn outcome_toast(acted: Acted, outcome: ActionOutcome) -> Option<(ToastKind, Key)> {
    use ActionOutcome::{Done, NotSent, Refused, Unconfirmed};
    let limited = outcome == Refused(Some(WsErrorCode::RateLimited));
    let failed = match (acted, outcome) {
        (Acted::Pin(true), Done) => return Some((ToastKind::Success, Key::ToastPinned)),
        (Acted::Pin(false), Done) => return Some((ToastKind::Success, Key::ToastUnpinned)),
        (_, Done) | (Acted::Edit | Acted::React, Unconfirmed) => return None,
        (Acted::Pin(true), _) => Key::ToastPinFailed,
        (Acted::Pin(false), _) => Key::ToastUnpinFailed,
        (Acted::Delete, _) => Key::ToastDeleteFailed,
        (Acted::Edit, _) => Key::ToastEditFailed,
        (Acted::React, _) if limited => Key::ReactionSlowDown,
        (Acted::React, Refused(Some(WsErrorCode::ReactionLimit))) => Key::ReactionLimit,
        (Acted::React, _) => Key::ReactionFailed,
        (Acted::MarkUnread, _) if limited => Key::MarkUnreadSlowDown,
        (Acted::MarkUnread, NotSent | Unconfirmed) => Key::MarkUnreadNotSent,
        (Acted::MarkUnread, Refused(_)) => Key::MarkUnreadFailed,
    };
    Some((ToastKind::Error, failed))
}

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
    session: SessionId,
    /// The list that draws the field.
    list: Entity<MessageList>,
    _events: Subscription,
    _row_gone: Subscription,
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
    /// What the viewer may do with `row` in its own channel.
    pub fn affordances_for(&self, row: &MessageRow, cx: &App) -> Affordances {
        let Some(session) = self.session(cx) else {
            return Affordances::default();
        };
        let m = self.models.read(cx);
        let Some(me) = m.servers.read(cx).user(session) else {
            return Affordances::default();
        };
        // A thread has no verdicts of its own: its parent's hold in it.
        let threads = m.threads.read(cx);
        let thread = threads.get(session, row.channel);
        let authority = thread.map_or(row.channel, |t| t.parent);
        let channel = m.shown_tree().read(cx).channel(authority).cloned();
        let mut gates = affordances(row, channel.as_deref(), me);
        // Only a DM lets everyone pin; a channel nobody knows does not.
        gates.pin &= channel.is_some() || m.direct.read(cx).is_dm(session, row.channel);
        // A reply is written in the message box of the row's pane.
        let shown = self.shown(row.channel, cx).is_some();
        gates.reply &= shown;
        gates.edit &= shown;
        // A thread that is closed to the viewer keeps its messages as they
        // are; taking one out stays possible.
        if thread.is_some_and(|t| !t.may_write(t.rights(channel.as_deref(), Some(me)))) {
            gates.react = false;
            gates.reply = false;
            gates.edit = false;
            gates.pin = false;
        }
        gates.create_thread &=
            Some(row.channel) == self.open_channel() && m.threads_enabled(session);
        gates.copy_id = row.server_id().is_some() && self.chat.developer_mode();
        gates
    }

    /// [`Self::affordances_for`] with what is off right now.
    pub(crate) fn gates_for(&self, row: &MessageRow, cx: &App) -> Gates {
        let mut can = self.affordances_for(row, cx);
        let react_off = self.react_off(row.channel, cx);
        // Where the channel takes no reactions the buttons stay, greyed out.
        can.react |= react_off.is_some()
            && row.server_id().is_some()
            && row.state == RowState::Delivered
            && self.takes_actions(row.channel, cx);
        let offline = super::offline::is_offline(&self.models, cx)
            .then(|| Text::new(Key::Reconnecting).resolve());
        Gates {
            can,
            react_off,
            offline,
        }
    }

    /// Whether `channel` is not a thread closed to the viewer.
    fn takes_actions(&self, channel: ChannelId, cx: &App) -> bool {
        let Some(session) = self.session(cx) else {
            return false;
        };
        let m = self.models.read(cx);
        let threads = m.threads.read(cx);
        threads.get(session, channel).is_none_or(|t| {
            let parent = m.shown_tree().read(cx).channel(t.parent).cloned();
            let me = m.servers.read(cx).user(session);
            t.may_write(t.rights(parent.as_deref(), me))
        })
    }

    /// Why the viewer cannot react in `channel` now: no connection, a
    /// timeout, or a channel (a thread's parent) that takes no reactions.
    pub(super) fn react_off(&self, channel: ChannelId, cx: &App) -> Option<SharedString> {
        if super::offline::is_offline(&self.models, cx) {
            return Some(Text::new(Key::Reconnecting).resolve());
        }
        let session = self.session(cx)?;
        let m = self.models.read(cx);
        let now_ms = now_unix_ms();
        if let Some(until) = m.timed_out_until(session, now_ms, cx) {
            let time = super::posting::moment(m, until, cx);
            return Some(Text::new(Key::ReactionTimedOut).arg("time", time).resolve());
        }
        let threads = m.threads.read(cx);
        let authority = threads.get(session, channel).map_or(channel, |t| t.parent);
        let channel = m.shown_tree().read(cx).channel(authority);
        (channel.is_some_and(|c| c.can_react == Some(false)))
            .then(|| Text::new(Key::ReactionChannelLocked).resolve())
    }

    /// The message box and list `channel` is shown with: the main pane's,
    /// the thread panel's or the DM popup's.
    pub(super) fn shown(&self, channel: ChannelId, cx: &App) -> Option<Shown> {
        if let Some(open) = self.open.as_ref().filter(|o| o.channel == channel) {
            return Some(Shown {
                message_box: self.message_box.clone(),
                list: open.list.clone(),
            });
        }
        (self.thread_panel.read(cx).shown(channel)).or_else(|| self.dock.read(cx).shown(channel))
    }

    /// Every message box.
    fn boxes(&self, cx: &App) -> [Entity<MessageBox>; 3] {
        [
            self.message_box.clone(),
            self.thread_panel.read(cx).message_box().clone(),
            self.dock.read(cx).message_box().clone(),
        ]
    }

    /// The message box the keyboard is in.
    pub(super) fn focused_box(&self, window: &Window, cx: &App) -> Option<Entity<MessageBox>> {
        self.boxes(cx)
            .into_iter()
            .find(|b| b.read(cx).composer.is_focused(window, cx))
    }

    /// Whether an input method is composing in a message box, the edit field
    /// or a voice channel's status field.
    pub(super) fn composing(&self, cx: &App) -> bool {
        self.boxes(cx)
            .iter()
            .any(|b| b.read(cx).composer.is_composing(cx))
            || self.editing.as_ref().is_some_and(|e| e.composing(cx))
            || self.rooms.composing(cx)
    }

    /// The reply being written in the main message box, if any.
    pub fn replying(&self, cx: &App) -> Option<Replying> {
        self.message_box.read(cx).replying().cloned()
    }

    /// The main pane's message box (its list and reply).
    pub fn message_box(&self) -> &Entity<MessageBox> {
        &self.message_box
    }

    /// Whether the reply being written is to `row`.
    pub(super) fn replies_to(&self, row: &MessageRow, cx: &App) -> bool {
        let Some(id) = row.server_id() else {
            return false;
        };
        self.shown(row.channel, cx).is_some_and(|p| {
            let replying = p.message_box.read(cx).replying();
            replying.is_some_and(|r| r.message == id)
        })
    }

    /// Starts a reply to `row` (Reply) in the message box of the pane it is
    /// shown in, which takes the focus.
    pub fn start_reply(&mut self, row: &MessageRow, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(p) = self.shown(row.channel, cx) {
            p.message_box
                .update(cx, |b, cx| b.start_reply(row, window, cx));
            cx.notify();
        }
    }

    /// Escape in a message box or the edit field: ends the edit or the
    /// reply there. Returns whether there was one.
    pub(super) fn escape_writing(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self
            .editing
            .as_ref()
            .is_some_and(|e| e.field.is_focused(window, cx))
        {
            self.cancel_edit(window, cx);
            return true;
        }
        let Some(b) = self.focused_box(window, cx) else {
            return false;
        };
        if b.read(cx).replying().is_none() {
            return false;
        }
        b.update(cx, |b, cx| b.cancel_reply(cx));
        cx.notify();
        true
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
        if let Some(e) = self.editing.as_ref()
            && e.row.key == row.key
            && e.row.channel == row.channel
        {
            e.field.focus(window, cx);
            return;
        }
        let drafts = self.models.read(cx).drafts.read(cx);
        let kept = (self.session(cx))
            .zip(row.server_id())
            .and_then(|(session, id)| drafts.edit(session, id, &row.content))
            .map(str::to_owned);
        let content = kept.unwrap_or_else(|| row.content.to_string());
        self.open_edit(row, &content, window, cx);
    }

    /// Closes the edit field, keeping a changed text for the next time the
    /// message is edited.
    fn end_edit(&mut self, cx: &mut Context<Self>) -> Option<Editing> {
        let e = self.editing.take()?;
        e.list.update(cx, |l, cx| l.hold_row(None, cx));
        self.keep_edit(&e, cx);
        Some(e)
    }

    /// Keeps the changed text of `e` for the next edit of its message.
    fn keep_edit(&self, e: &Editing, cx: &mut App) {
        let text = apply_picked_mentions(e.field.value(cx).trim(), &e.picks);
        if let Some(id) = e.row.server_id()
            && !text.is_empty()
            && text != *e.row.content
        {
            let base = e.row.content.to_string();
            let drafts = self.models.read(cx).drafts.clone();
            drafts.update(cx, |d, _| d.keep_edit(e.session, id, base, text));
        }
    }

    /// The window is going (close to tray): a half-typed edit is kept.
    pub(crate) fn stash_edit(&mut self, cx: &mut App) {
        if let Some(e) = self.editing.take() {
            self.keep_edit(&e, cx);
        }
    }

    fn forget_edit(&self, session: SessionId, message: MessageId, cx: &mut App) {
        let drafts = self.models.read(cx).drafts.clone();
        drafts.update(cx, |d, _| d.drop_edit(session, message));
    }

    /// The edited message left the list: deleted, or its row let go.
    fn edit_row_gone(&mut self, deleted: bool, window: &mut Window, cx: &mut Context<Self>) {
        let focused = self
            .editing
            .as_ref()
            .is_some_and(|e| e.field.is_focused(window, cx));
        let Some(e) = self.end_edit(cx) else {
            return;
        };
        if focused {
            match self.shown(e.row.channel, cx) {
                Some(p) => p.message_box.read(cx).composer.clone().focus(window, cx),
                None => self.composer.focus(window, cx),
            }
        }
        if deleted && let Some(id) = e.row.server_id() {
            self.forget_edit(e.session, id, cx);
        }
        let key = if deleted {
            Key::ToastEditDeleted
        } else {
            Key::ToastEditRowGone
        };
        Toast::new(ToastKind::Warning, Text::new(key)).show(cx);
        cx.notify();
    }

    fn open_edit(
        &mut self,
        row: &Arc<MessageRow>,
        content: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(((shown, id), session)) = self
            .shown(row.channel, cx)
            .zip(row.server_id())
            .zip(self.session(cx))
        else {
            return;
        };
        self.end_pick(cx);
        let old = self.end_edit(cx).map(|e| e.row);
        self.forget_edit(session, id, cx);
        let field = ComposerEditor::new(Text::new(Key::EditLabel), window, cx);
        field.focus(window, cx);
        let (text, picks) = {
            let names = self.names.borrow();
            readable_mentions(content, |token| names.token_name(token))
        };
        field.insert(&text, window, cx);
        let events = field.subscribe(window, cx, |this, ev, window, cx| match ev {
            ComposerEvent::Submit => this.save_edit(window, cx),
            ComposerEvent::Changed => {
                if let Some(e) = this.editing.as_mut() {
                    e.error = None;
                }
                this.remeasure_edited(cx);
            }
        });
        self.sent_edit = None;
        let row_gone = cx.subscribe_in(
            &shown.list,
            window,
            |this, _, ev: &MessageListEvent, window, cx| {
                if let MessageListEvent::HeldRowGone { deleted } = *ev {
                    this.edit_row_gone(deleted, window, cx);
                }
            },
        );
        let held = (row.key, field.focus_handle(cx));
        self.editing = Some(Editing {
            row: Arc::clone(row),
            field,
            picks,
            error: None,
            session,
            list: shown.list.clone(),
            _events: events,
            _row_gone: row_gone,
        });
        if let Some(row) = old {
            self.remeasure_row(&row, cx);
        }
        self.remeasure_edited(cx);
        // Up may pick a row above the fold: the field must be on screen.
        let key = row.key;
        shown.list.update(cx, |l: &mut MessageList, cx| {
            l.hold_row(Some(held), cx);
            l.reveal_key(key, cx);
        });
        cx.notify();
    }

    /// Closes the edit field without saving (Escape, the cancel link); the
    /// composer takes the focus back.
    pub fn cancel_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(e) = self.editing.take() {
            e.list.update(cx, |l, cx| l.hold_row(None, cx));
            if let Some(id) = e.row.server_id() {
                self.forget_edit(e.session, id, cx);
            }
            self.remeasure_row(&e.row, cx);
            match self.shown(e.row.channel, cx) {
                Some(p) => p.message_box.read(cx).composer.clone().focus(window, cx),
                None => self.composer.focus(window, cx),
            }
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
        if text != *e.row.content {
            let typed = self.models.read(cx).with_emoji(e.session, typed.trim(), cx);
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
        // A caption can be emptied: the files stay.
        if text.is_empty() && row.attachments.is_empty() {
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
        let Some(session) = self.session(cx) else {
            return;
        };
        self.edits_sent = self.edits_sent.wrapping_add(1);
        let this_edit = Some((self.edits_sent, row.channel));
        self.sent_edit = this_edit;
        let answer = self.chat.message_action(
            session,
            row.channel,
            message,
            MessageAction::Edit {
                content: content.clone(),
            },
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            let unconfirmed = match answer.await {
                Some(ActionOutcome::Unconfirmed) => true,
                Some(ActionOutcome::Refused(_) | ActionOutcome::NotSent) => false,
                _ => return,
            };
            let done = this.update_in(cx, |s, window, cx| {
                let shown = s
                    .shown(row.channel, cx)
                    .filter(|_| s.session(cx) == Some(session))
                    .filter(|p| {
                        let window = p.list.read(cx).window();
                        window.read(cx).row_by_id(message).is_some()
                    });
                // An unconfirmed edit may have arrived all the same.
                let arrived = shown.as_ref().is_some_and(|p| {
                    let window = p.list.read(cx).window().read(cx);
                    window
                        .row_by_id(message)
                        .is_some_and(|r| *r.row.content == content)
                });
                if unconfirmed && arrived {
                    return;
                }
                let Some(shown) = shown.filter(|_| s.sent_edit == this_edit) else {
                    // The reader moved on: the field stays closed.
                    if s.session(cx) == Some(session) {
                        let base = row.content.to_string();
                        let drafts = s.models.read(cx).drafts.clone();
                        drafts.update(cx, |d, _| d.keep_edit(session, message, base, content));
                        let key = if unconfirmed {
                            Key::ToastEditUnconfirmed
                        } else {
                            Key::ToastEditFailed
                        };
                        Toast::new(ToastKind::Error, Text::new(key)).show(cx);
                    }
                    return;
                };
                // Text being written keeps the focus, and so do the settings.
                let composer = shown.message_box.read(cx).composer.clone();
                let writing = !composer.value(cx).is_empty();
                let settings = s.under_settings(cx).then(|| window.focused(cx)).flatten();
                s.open_edit(&row, &content, window, cx);
                if let Some(e) = s.editing.as_mut() {
                    e.error = Some(Text::new(if unconfirmed {
                        Key::EditUnconfirmed
                    } else {
                        Key::EditFailed
                    }));
                }
                if let Some(focus) = settings {
                    window.focus(&focus, cx);
                } else if writing {
                    composer.focus(window, cx);
                }
                s.remeasure_edited(cx);
                cx.notify();
            });
            drop(done);
        })
        .detach();
    }

    /// Drops the edit of a message in `channel`, which is no longer shown.
    pub(crate) fn drop_edit_in(&mut self, channel: ChannelId, cx: &mut Context<Self>) {
        self.sent_edit = self.sent_edit.filter(|(_, at)| *at != channel);
        if self
            .editing
            .as_ref()
            .is_some_and(|e| e.row.channel == channel)
        {
            self.end_edit(cx);
            cx.notify();
        }
    }

    /// Up in an empty message box: edits the viewer's newest message there
    /// that can be edited. Returns whether it began an edit.
    pub(crate) fn edit_last(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.editing.is_some() {
            return false;
        }
        let Some(b) = self.focused_box(window, cx) else {
            return false;
        };
        let b = b.read(cx);
        if b.composer.is_composing(cx) || !b.composer.value(cx).is_empty() {
            return false;
        }
        let Some(shown) = b.place().and_then(|(_, channel)| self.shown(channel, cx)) else {
            return false;
        };
        let last = shown
            .list
            .read(cx)
            .window()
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
        let gates = self.gates_for(row, cx);
        if row.is_server_row() {
            server_row_menu(row, &gates, shell)
        } else {
            let names = self.names.borrow();
            let readable = named_mentions(&row.content, |token| names.token_name(token)).0;
            menu_items(row, readable, &gates, shell)
        }
    }

    /// Opens the window that reports `row` to the moderators.
    fn ask_report(&self, row: &MessageRow, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(session) = self.session(cx) {
            self.chat
                .report_message(&self.overlay, session, row, window, cx);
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
        if let Some(row) = self.editing.as_ref().map(|e| Arc::clone(&e.row)) {
            self.remeasure_row(&row, cx);
        }
    }

    fn remeasure_row(&mut self, row: &MessageRow, cx: &mut Context<Self>) {
        if let Some(p) = self.shown(row.channel, cx) {
            p.list
                .update(cx, |l: &mut MessageList, cx| l.remeasure_key(row.key, cx));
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
        let Some(session) = self.session(cx) else {
            return;
        };
        let acted = Acted::of(&action);
        if action == MessageAction::MarkUnread {
            let main = self.open.as_ref().filter(|o| o.channel == channel);
            if let Some(pane) = main.map(|o| o.pane.clone()) {
                pane.update(cx, |c, _| c.forget_seen());
            }
            self.dock.update(cx, |d, cx| d.forget_seen(channel, cx));
        }
        let answer = self
            .chat
            .message_action(session, channel, message, action, cx);
        cx.spawn(async move |this, cx| {
            let Some((kind, key)) = answer.await.and_then(|o| outcome_toast(acted, o)) else {
                return;
            };
            let said = this.update(cx, |s, cx| {
                // An answer for a server no longer on screen says nothing here.
                if s.session(cx) == Some(session) {
                    Toast::new(kind, Text::new(key)).show(cx);
                }
            });
            drop(said);
        })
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
            let text = super::messages::plain_text(&row.content, &self.names.borrow());
            Text::new(Key::DeletePreview)
                .arg(
                    "author",
                    super::messages::author_names(row, &self.names.borrow()).0,
                )
                .arg("text", super::delete_preview::says(row, text))
        });
        let body = std::iter::once(Text::new(Key::DeleteBody))
            .chain(preview)
            .chain(std::iter::once(Text::new(Key::DeleteShiftTip)))
            .collect();
        let dialog = ConfirmDialog::ask(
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
        if let Some(session) = self.models.read(cx).navigator.read(cx).session() {
            self.dialog_shows(session, channel, dialog.entity_id());
        }
    }
}

/// The link that names a message; pasted in a chat of its server it opens
/// the message.
fn message_link(channel: ChannelId, message: MessageId) -> String {
    format!("owncord://message/{}/{}", channel.get(), message.get())
}

/// Copy Link and Open Link, first in the menu of a right-clicked link. Open
/// Link does what a click on the link does.
pub(super) fn link_items(
    link: super::messages::PressedLink,
    shell: WeakEntity<ServerShell>,
) -> Vec<MenuItem> {
    let super::messages::PressedLink { url, rich, ix, .. } = link;
    let copy = MenuItem::new(Text::new(Key::MenuCopyWebLink), move |_, cx| {
        cx.write_to_clipboard(ClipboardItem::new_string(url.clone()));
        Toast::new(ToastKind::Success, Text::new(Key::ToastLinkCopied)).show(cx);
    })
    .icon(IconName::Link);
    let open = MenuItem::new(Text::new(Key::MenuOpenLink), move |window, cx| {
        super::leaving::follow_link(&shell, &rich, ix, window, cx);
    })
    .icon(IconName::ExternalLink);
    vec![copy, open, MenuItem::separator()]
}

/// `items` with Copy for the `selected` part of the message, over Copy Text.
pub(super) fn with_selection(mut items: Vec<MenuItem>, selected: Option<String>) -> Vec<MenuItem> {
    let Some(selected) = selected else {
        return items;
    };
    let copy = MenuItem::new(Text::new(Key::MenuCopySelection), move |_, cx| {
        cx.write_to_clipboard(ClipboardItem::new_string(selected.clone()));
        Toast::new(ToastKind::Success, Text::new(Key::ToastCopied)).show(cx);
    })
    .icon(IconName::Copy);
    let whole = Text::new(Key::MenuCopyText).resolve();
    let at = items.iter().position(|i| i.label() == whole.as_ref());
    items.insert(at.unwrap_or(0), copy);
    items
}

/// `item` with its key, or greyed out with the reason under its label.
fn usable(item: MenuItem, off: Option<&SharedString>, key: Option<MenuKey>) -> MenuItem {
    match (off, key) {
        (Some(why), _) => item.disabled(true).detail(Some(why.clone())),
        (None, Some(key)) => item.key(key),
        (None, None) => item,
    }
}

/// Why a new emoji cannot go on `row`: the viewer cannot react now, or the
/// message has as many as it takes.
pub(super) fn add_off(row: &MessageRow, gates: &Gates) -> Option<SharedString> {
    let full = row.reactions.len() >= MAX_DISTINCT_REACTIONS;
    (gates.react_off.clone()).or_else(|| full.then(|| Text::new(Key::ReactionLimit).resolve()))
}

/// The message menu for `row` (right click or More): today's order, with
/// what the viewer may do; what does not work right now is greyed out.
/// `text` is what Copy Text copies.
fn menu_items(
    row: &Arc<MessageRow>,
    text: String,
    gates: &Gates,
    shell: &WeakEntity<ServerShell>,
) -> Vec<MenuItem> {
    let off = gates.offline.as_ref();
    let react_off = add_off(row, gates);
    let gates = gates.can;
    let mut items = Vec::new();
    if let Some(message) = row.server_id().filter(|_| gates.react) {
        let (shell, channel) = (shell.clone(), row.channel);
        let add = MenuItem::new(Text::new(Key::MenuAddReaction), move |window, cx| {
            drop(shell.update(cx, |s, cx| {
                s.open_reaction_picker(channel, message, window, cx);
            }));
        })
        .icon(IconName::FaceSlightlySmilingPlus);
        items.push(usable(add, react_off.as_ref(), None));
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
    if gates.forward {
        let (shell, row) = (shell.clone(), Arc::clone(row));
        let forward = MenuItem::new(Text::new(Key::MenuForward), move |window, cx| {
            drop(shell.update(cx, |s, cx| s.open_forward(&row, window, cx)));
        })
        .icon(IconName::Forward);
        items.push(usable(forward, off, Some(MenuKey::Letter('F'))));
    }
    if gates.edit {
        let (shell, row) = (shell.clone(), Arc::clone(row));
        items.push(
            MenuItem::new(Text::new(Key::MenuEdit), move |window, cx| {
                drop(shell.update(cx, |s, cx| s.start_edit(&row, window, cx)));
            })
            .icon(IconName::Pencil)
            .key(MenuKey::Letter('E')),
        );
    }
    if gates.create_thread {
        let (shell, row) = (shell.clone(), Arc::clone(row));
        let create = MenuItem::new(Text::new(Key::MenuCreateThread), move |window, cx| {
            drop(shell.update(cx, |s, cx| s.open_create_thread(&row, window, cx)));
        })
        .icon(IconName::MessagesSquare);
        items.push(usable(create, off, Some(MenuKey::Letter('T'))));
    }
    let copy = (!row.content.is_empty()).then(|| {
        MenuItem::new(Text::new(Key::MenuCopyText), move |_, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
            Toast::new(ToastKind::Success, Text::new(Key::ToastCopied)).show(cx);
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
        MenuItem::new(Text::new(Key::MenuCopyMessageLink), move |_, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(link.clone()));
            Toast::new(ToastKind::Success, Text::new(Key::ToastMessageLinkCopied)).show(cx);
        })
        .icon(IconName::Link)
    });
    if copy.is_some() || pin.is_some() || link.is_some() {
        divide(&mut items);
        items.extend(copy);
        items.extend(pin);
        items.extend(unread);
        items.extend(link);
    }
    if gates.delete {
        divide(&mut items);
        items.push(delete_item(row, off, shell));
    }
    if gates.report {
        if !gates.delete {
            divide(&mut items);
        }
        items.push(report_item(row, shell));
    }
    if let Some(copy) = copy_id_item(row, &gates) {
        divide(&mut items);
        items.push(copy);
    }
    if items.last().is_some_and(MenuItem::is_separator) {
        items.pop();
    }
    items
}

fn delete_item(
    row: &Arc<MessageRow>,
    off: Option<&SharedString>,
    shell: &WeakEntity<ServerShell>,
) -> MenuItem {
    let (shell, row) = (shell.clone(), Arc::clone(row));
    let delete = MenuItem::new(Text::new(Key::MenuDelete), move |window, cx| {
        drop(shell.update(cx, |s, cx| s.ask_delete(&row, window, cx)));
    })
    .icon(IconName::Trash)
    .danger();
    usable(delete, off, Some(MenuKey::Delete))
}

/// Copy Message ID, for developer mode.
fn copy_id_item(row: &MessageRow, can: &Affordances) -> Option<MenuItem> {
    let message = row.server_id().filter(|_| can.copy_id)?;
    Some(MenuItem::new(Text::new(Key::MenuCopyId), move |_, cx| {
        toast::copy(message.to_string(), Key::ToastMessageIdCopied, cx);
    }))
}

fn report_item(row: &Arc<MessageRow>, shell: &WeakEntity<ServerShell>) -> MenuItem {
    let (shell, row) = (shell.clone(), Arc::clone(row));
    MenuItem::new(Text::new(Key::MenuReport), move |window, cx| {
        drop(shell.update(cx, |s, cx| s.ask_report(&row, window, cx)));
    })
    .icon(IconName::Flag)
    .danger()
}

/// Starts a new group in `items`, unless it is empty or one just started.
fn divide(items: &mut Vec<MenuItem>) {
    if items.last().is_some_and(|i| !i.is_separator()) {
        items.push(MenuItem::separator());
    }
}

/// The menu of `row` as it is when it opens: a setting may have changed
/// since the row was drawn.
pub(crate) fn menu_source(row: &Arc<MessageRow>, shell: &WeakEntity<ServerShell>) -> MenuSource {
    let (row, shell) = (Arc::clone(row), shell.clone());
    Rc::new(move |cx| {
        shell
            .upgrade()
            .map(|s| s.read(cx).message_menu(&shell, &row, cx))
            .unwrap_or_default()
    })
}

/// The menu of a server-written row (a pin line, a welcome): Delete where
/// the viewer may delete it, and Copy Message ID.
pub(crate) fn server_row_menu(
    row: &Arc<MessageRow>,
    gates: &Gates,
    shell: &WeakEntity<ServerShell>,
) -> Vec<MenuItem> {
    let mut items = Vec::new();
    if gates.can.delete {
        items.push(delete_item(row, gates.offline.as_ref(), shell));
    }
    if let Some(copy) = copy_id_item(row, &gates.can) {
        divide(&mut items);
        items.push(copy);
    }
    items
}

/// The hover bar of `row` (UI-25): quick reactions, Edit (own messages)
/// or Reply (others'), Pin, Delete and More. `None` when the row offers nothing.
pub(crate) fn hover_bar(
    row: &Arc<MessageRow>,
    ix: usize,
    gates: &Gates,
    shell: &WeakEntity<ServerShell>,
    quick: &[(Arc<str>, Option<owncord_ui::EmojiPicture>)],
) -> Option<HoverBar> {
    let message = row.server_id()?;
    let channel = row.channel;
    let id = |name: &str| ElementId::NamedInteger(name.to_string().into(), ix as u64);
    let all = gates.clone();
    let (react_off, new_off) = (gates.react_off.clone(), add_off(row, gates));
    let (offline, gates) = (gates.offline.clone(), gates.can);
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
            buttons.push(
                HoverButton::emoji(
                    id(&format!("quick-{n}")),
                    SharedString::from(Arc::clone(&emoji)),
                    picture.clone(),
                    Text::new(Key::ActionReactWith).arg("name", emoji.to_string()),
                    move |_, cx| {
                        drop(shell.update(cx, |s, cx| {
                            s.toggle_reaction(channel, message, emoji.to_string(), mine, cx);
                        }));
                    },
                )
                .locked(react_off.clone()),
            );
        }
        let shell = shell.clone();
        buttons.push(
            HoverButton::icon(
                id("react"),
                IconName::FaceSlightlySmilingPlus,
                Text::new(Key::ActionReact),
                move |window, cx| {
                    drop(shell.update(cx, |s, cx| {
                        s.open_reaction_picker(channel, message, window, cx);
                    }));
                },
            )
            .locked(new_off),
        );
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
        buttons.push(
            HoverButton::icon(
                id("delete"),
                IconName::Trash,
                Text::new(Key::ActionDelete),
                move |window, cx| {
                    drop(shell.update(cx, |s, cx| s.ask_delete(&row, window, cx)));
                },
            )
            .locked(offline),
        );
    }
    let menu = menu_source(row, shell);
    if buttons.is_empty() && menu_items(row, String::new(), &all, shell).is_empty() {
        return None;
    }
    Some(HoverBar::new(buttons).more(id("more"), menu))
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
