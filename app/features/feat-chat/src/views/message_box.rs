//! What every message box shares (the main pane's, the thread panel's and
//! the DM popup's): the autocomplete list (UI-30), the reply bar (UI-26),
//! the GIF that waits to go (UI-125) and how its text becomes a message.
//! The composer itself is drawn by the pane's [`UploadTray`], under this
//! view.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, Pixels, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, Subscription, WeakEntity, Window, div, px,
};
use owncord_client::gifs::Gif;
use owncord_client::types::{
    Byline, ChannelId, MessageRow, MessageSticker, ReplyTo, SessionId, StickerRow, WindowKey,
};
use owncord_client::uploads::LONG_TEXT_FILE;
use owncord_ui::kit::{IconName, icon, tooltip};
use owncord_ui::{
    Button, ButtonKind, ComposerEditor, ComposerEvent, Key, Text, Theme, over_picture, pressable,
    pressable_on,
};
use owncord_viewmodel::autocomplete::apply_picked_mentions;
use owncord_viewmodel::slash::{self, SlashCommand, Slashed};
use owncord_viewmodel::{Draft, DraftKey, DraftReply, ViewModels};

use super::autocomplete::{Autocomplete, autocomplete_list, note_room};
use super::chat_bar::ChatBar;
use super::composer_ring::ComposerRing;
use super::gif_thumb::thumb;
use super::message_actions::Replying;
use super::message_pick::PickKeys;
use super::messages::Names;
use super::upload_tray::{FileSend, UploadTray};
use crate::actions::OpenGifs;
use crate::{ChatActions, SendAnswer, SendRejected};

/// The list, the reply and the sending of one message box.
pub struct MessageBox {
    pub(super) models: Entity<ViewModels>,
    pub(super) names: Names,
    pub(super) composer: ComposerEditor,
    chat: Rc<dyn ChatActions>,
    /// The conversation written in.
    at: Option<(SessionId, ChannelId)>,
    pub(super) autocomplete: Autocomplete,
    replying: Option<Replying>,
    /// The GIF that goes with the message.
    gif: Option<Gif>,
    /// The ring at the box's end (UI-52), and why a text did not go.
    ring: Entity<ComposerRing>,
    /// The box's files, once it is drawn with them.
    tray: Option<(WeakEntity<UploadTray>, Subscription)>,
    /// The most height the list's rows take.
    list_rows: Pixels,
    /// The room above the box in its pane, where the list hangs.
    room: Rc<Cell<Option<Pixels>>>,
    _composer: Subscription,
    _keys: Subscription,
    _window: Option<Subscription>,
    /// The texts last given back, as they stand at the front of their box.
    given_back: Option<(DraftKey, String)>,
    /// The text the box itself last put back.
    restored: Option<String>,
    /// What the keys do while a message of the conversation is picked.
    pick_keys: Option<PickKeys>,
}

impl MessageBox {
    pub(super) fn pick_keys(&self) -> Option<PickKeys> {
        self.pick_keys
    }

    pub(super) fn set_pick_keys(&mut self, keys: Option<PickKeys>, cx: &mut Context<Self>) {
        if self.pick_keys != keys {
            self.pick_keys = keys;
            cx.notify();
        }
    }
}

impl MessageBox {
    /// The parts around `composer`, which is in no conversation yet.
    pub(crate) fn new(
        models: Entity<ViewModels>,
        chat: Rc<dyn ChatActions>,
        names: Names,
        composer: ComposerEditor,
        list_rows: Pixels,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let typed = composer.subscribe(window, cx, |this, ev, window, cx| {
            if matches!(ev, ComposerEvent::Changed) {
                if !this.restored(&this.composer.value(cx)) {
                    this.restored = None;
                }
                this.refresh_autocomplete(window, cx);
                this.measure(cx);
            }
        });
        // Fields bind these keys to their own actions, which run before any
        // key listener (G-463): the list looks at them first.
        let me = cx.entity().downgrade();
        let keys = cx.intercept_keystrokes(move |ev, window, cx| {
            if ev.keystroke.modifiers.modified() {
                return;
            }
            let took = me
                .update(cx, |this, cx| this.list_key(&ev.keystroke.key, window, cx))
                .unwrap_or(false);
            if took {
                cx.stop_propagation();
            }
        });
        let ring = cx.new(|cx| ComposerRing::new(models.clone(), cx));
        // The line over the box counts down with the ring.
        let mut counted = false;
        cx.observe(&ring, move |_, ring, cx| {
            let counts = ring.read(cx).counts_down();
            if counts || counted {
                cx.notify();
            }
            counted = counts;
        })
        .detach();
        cx.on_release(Self::stash).detach();
        Self {
            models,
            ring,
            names,
            composer,
            chat,
            at: None,
            autocomplete: Autocomplete::default(),
            replying: None,
            tray: None,
            gif: None,
            list_rows,
            room: Rc::default(),
            _composer: typed,
            _keys: keys,
            _window: None,
            given_back: None,
            restored: None,
            pick_keys: None,
        }
    }

    /// The ring at the box's end.
    pub(crate) fn ring(&self) -> &Entity<ComposerRing> {
        &self.ring
    }

    /// The composer's text as it goes out: typed shortcodes as their emoji,
    /// picked mentions as id tokens, rewritten by the built-in command it
    /// starts with (UI-103), and the GIF's address on a line of its own; the
    /// command that lacks its text otherwise.
    fn outgoing(&self, session: SessionId, cx: &App) -> Result<String, SlashCommand> {
        let typed = self.composer.value(cx);
        let typed = self.models.read(cx).with_emoji(session, &typed, cx);
        let text = apply_picked_mentions(&typed, &self.autocomplete.picks);
        let text = match slash::apply(&text) {
            None => text,
            Some(Slashed::Text(text)) => text,
            Some(Slashed::NeedsText(command)) => return Err(command),
        };
        Ok(match &self.gif {
            None => text,
            Some(gif) if text.trim().is_empty() => gif.url.to_string(),
            Some(gif) => format!("{}\n{}", text.trim_end(), gif.url),
        })
    }

    /// Tells the ring what the box holds.
    fn measure(&mut self, cx: &mut Context<Self>) {
        let text = match self.at {
            Some((session, _)) => self.outgoing(session, cx).unwrap_or_default(),
            None => String::new(),
        };
        if self.ring.update(cx, |r, cx| r.typed(&text, cx)) {
            cx.notify();
        }
    }

    /// The conversation written in.
    pub(super) fn place(&self) -> Option<(SessionId, ChannelId)> {
        self.at
    }

    /// The open list's keys. An input method that is composing keeps them.
    fn list_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.autocomplete_open()
            || !self.composer.is_focused(window, cx)
            || self.composer.is_composing(cx)
        {
            return false;
        }
        // The caret moves after this: look at the word again then.
        if matches!(key, "left" | "right" | "home" | "end") {
            cx.defer_in(window, Self::refresh_autocomplete);
            return false;
        }
        // A click took the caret off the word: the key is the field's.
        if matches!(key, "up" | "down" | "tab" | "enter") && !self.caret_in_token(window, cx) {
            self.autocomplete_reset();
            cx.notify();
            return false;
        }
        match key {
            "up" => self.autocomplete_move(-1, cx),
            "down" => self.autocomplete_move(1, cx),
            "tab" | "enter" => {
                let ix = self.autocomplete_pick().unwrap_or(0);
                self.autocomplete_pick_row(ix, window, cx);
            }
            "escape" => self.autocomplete_dismiss(cx),
            _ => return false,
        }
        true
    }

    /// The composer's text with its picked mentions and reply.
    fn draft(&self, cx: &App) -> Draft {
        Draft {
            text: self.composer.value(cx).to_string(),
            picks: self.autocomplete.picks.clone(),
            reply: self.replying.as_ref().map(|r| DraftReply {
                to: ReplyTo {
                    id: r.message,
                    ping: r.ping,
                },
                name: r.name.to_string(),
            }),
            gif: self.gif.clone(),
        }
    }

    /// Hands what the composer holds over to be kept across a restart.
    pub(crate) fn keep_draft(&self, cx: &mut Context<Self>) {
        if let Some((session, channel)) = self.at {
            let draft = self.draft(cx).into();
            self.chat.keep_draft(session, channel, draft, cx);
        }
    }

    /// The window is going (close to tray): what the box holds stays the
    /// conversation's draft for the next one.
    fn stash(&mut self, cx: &mut App) {
        let Some((session, channel)) = self.at else {
            return;
        };
        let draft = self.draft(cx);
        if !draft.is_empty() {
            let drafts = self.models.read(cx).drafts.clone();
            drafts.update(cx, |d, _| d.set(DraftKey { session, channel }, draft));
        }
    }

    /// Closes the list: the box was locked under it.
    pub(crate) fn close_list(&mut self, cx: &mut Context<Self>) {
        self.autocomplete_reset();
        cx.notify();
    }

    /// Leaves the conversation: its text, picked mentions and reply become
    /// its draft.
    pub(crate) fn park(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((session, channel)) = self.at.take() else {
            return;
        };
        self.composer.end_composition(window, cx);
        let draft = self.draft(cx);
        let key = DraftKey { session, channel };
        self.autocomplete.picks.clear();
        self.autocomplete_reset();
        self.replying = None;
        self.gif = None;
        self._window = None;
        let drafts = self.models.read(cx).drafts.clone();
        drafts.update(cx, |d, _| d.set(key, draft));
        self.composer.set_value("", window, cx);
        self.ring.update(cx, |r, cx| {
            r.cleared(cx);
            r.set_channel(None, cx);
        });
        cx.notify();
    }

    /// Enters a conversation and takes its draft back; returns its text.
    pub(crate) fn enter(
        &mut self,
        session: SessionId,
        channel: ChannelId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> String {
        self.at = Some((session, channel));
        self.ring.update(cx, |r, cx| r.set_channel(self.at, cx));
        let entity = self
            .models
            .update(cx, |m, cx| m.window(WindowKey(channel), cx));
        // A reply to a message that is deleted meanwhile has no original.
        self._window = Some(cx.observe(&entity, |this, w, cx| {
            let gone = this
                .replying
                .as_ref()
                .is_some_and(|r| w.read(cx).was_deleted(r.message));
            if gone {
                this.cancel_reply(cx);
            }
        }));
        let key = DraftKey { session, channel };
        let drafts = self.models.read(cx).drafts.clone();
        let draft = drafts.update(cx, |d, _| d.take(key));
        // `set_value` leaves the caret at the start (G-466); the composer
        // is empty here, so an insert puts the caret after the draft.
        if !draft.text.is_empty() {
            self.composer.insert(&draft.text, window, cx);
        }
        self.autocomplete.picks = draft.picks;
        self.gif = draft.gif;
        self.replying = draft.reply.and_then(|r| {
            let w = entity.read(cx);
            let row = w.row_by_id(r.to.id);
            (!w.was_deleted(r.to.id)).then(|| Replying {
                message: r.to.id,
                name: r.name.into(),
                ping: r.to.ping,
                mentionable: row.is_none_or(|w| self.mentionable(session, &w.row, cx)),
            })
        });
        self.measure(cx);
        draft.text
    }

    /// Whether a reply to `row` can mention its author.
    fn mentionable(&self, session: SessionId, row: &MessageRow, cx: &App) -> bool {
        let me = self.models.read(cx).servers.read(cx).user(session);
        row.byline == Byline::Member && Some(row.author) != me
    }

    /// The reply being written, if any.
    pub fn replying(&self) -> Option<&Replying> {
        self.replying.as_ref()
    }

    /// Starts a reply to `row`; the composer takes the focus.
    pub(crate) fn start_reply(
        &mut self,
        row: &MessageRow,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(message), Some((session, _))) = (row.server_id(), self.at) else {
            return;
        };
        let mentionable = self.mentionable(session, row, cx);
        self.replying = Some(Replying {
            message,
            name: super::messages::author_names(row, &self.names.borrow())
                .0
                .into(),
            ping: mentionable,
            mentionable,
        });
        self.keep_draft(cx);
        self.composer.focus(window, cx);
        cx.notify();
    }

    /// Drops the reply (the bar's close button, Escape).
    pub(crate) fn cancel_reply(&mut self, cx: &mut Context<Self>) {
        if self.replying.take().is_some() {
            self.keep_draft(cx);
            cx.notify();
        }
    }

    /// Turns the reply's mention of the author on or off. The composer
    /// keeps the focus (G-421: a click on a part that takes none blurs it).
    fn toggle_reply_ping(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(r) = self.replying.as_mut().filter(|r| r.mentionable) {
            r.ping = !r.ping;
            self.keep_draft(cx);
            cx.notify();
        }
        self.composer.focus(window, cx);
    }

    /// Sends the composer's text (Enter): typed shortcodes as their emoji,
    /// picked mentions as id tokens. Only a message of nothing but
    /// whitespace is not sent, unless `tray` has files for it; one that is
    /// too long, or was not queued, stays in the composer. Returns whether
    /// it went out.
    pub(crate) fn send(
        &mut self,
        tray: &Entity<UploadTray>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        // An Enter the input method did not take while the composer still
        // holds marked text means the input method dropped its composition
        // without saying so (G-240): keep the text as typed, send next time.
        if self.composer.is_composing(cx) {
            self.composer.end_composition(window, cx);
            return false;
        }
        let Some((session, channel)) = self.at else {
            return false;
        };
        let text = match self.outgoing(session, cx) {
            Ok(text) => text,
            Err(command) => {
                self.ring.update(cx, |r, cx| r.needs_text(command, cx));
                cx.notify();
                return false;
            }
        };
        let nothing = text.trim().is_empty();
        if nothing && !tray.read(cx).has_files(cx) {
            return false;
        }
        // Too long, or too soon in slow mode: the text stays and the ring
        // says why.
        if !self.ring.update(cx, |r, cx| r.may_send(&text, cx)) {
            cx.notify();
            return false;
        }
        let reply = self.replying.as_ref().map(|r| ReplyTo {
            id: r.message,
            ping: r.ping,
        });
        let typed = self.draft(cx);
        let files = tray.update(cx, |t, cx| t.send(&text, reply, cx));
        let sent = match (files, reply) {
            (FileSend::Sent(answer), _) => Ok(answer),
            (FileSend::Kept(None), _) => return false,
            (FileSend::Kept(Some(why)), _) => Err(why),
            (FileSend::NoFiles, _) if nothing => return false,
            (FileSend::NoFiles, Some(to)) => self.chat.send_reply(session, channel, text, to, cx),
            (FileSend::NoFiles, None) => self.chat.send_message(session, channel, text, cx),
        };
        let answer = match sent {
            Ok(answer) => answer,
            Err(why) => return self.refused(why, !nothing, cx),
        };
        self.await_answer(answer, DraftKey { session, channel }, typed, window, cx);
        self.composer.set_value("", window, cx);
        self.ring.update(cx, ComposerRing::cleared);
        self.autocomplete.picks.clear();
        self.autocomplete_reset();
        self.replying = None;
        self.gif = None;
        self.keep_draft(cx);
        cx.notify();
        true
    }

    /// `tray` holds this box's files. What it takes may change while the line
    /// of a long text stands.
    pub(super) fn hold_tray(&mut self, tray: &Entity<UploadTray>, cx: &mut Context<Self>) {
        let follow = cx.observe(tray, |b, _, cx| {
            if b.ring.read(cx).is_too_long() {
                cx.notify();
            }
        });
        self.tray = Some((tray.downgrade(), follow));
    }

    /// "Send as message.txt" on the line of a text that is too long; `None`
    /// where the file would not be taken.
    fn as_file_button(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.ring.read(cx).is_too_long() {
            return None;
        }
        let tray = self.tray.as_ref()?.0.upgrade()?;
        let bytes = self.composer.value(cx).trim().len();
        if !tray.read(cx).takes_long_text(bytes, cx) {
            return None;
        }
        let me = cx.entity().downgrade();
        let name = tray.read(cx).name("composer-as-file");
        let id = SharedString::from(name.clone());
        Some(
            div()
                .debug_selector(move || name)
                .flex_none()
                .child(
                    Button::new(
                        id,
                        ButtonKind::Secondary,
                        Text::new(Key::ComposerTooLongAsFile).arg("name", LONG_TEXT_FILE),
                    )
                    .small()
                    .on_click(move |window, cx| {
                        me.update(cx, |b, cx| b.text_to_file(window, cx)).ok();
                    }),
                )
                .into_any_element(),
        )
    }

    /// Moves the text of the box into a file that waits with the others: it
    /// goes with the next Enter, and more can be typed beside it.
    fn text_to_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tray) = self.tray.as_ref().and_then(|t| t.0.upgrade()) else {
            return;
        };
        self.composer.end_composition(window, cx);
        // As typed: a file knows no mentions.
        let text = self.composer.value(cx).trim().to_owned();
        if !tray.update(cx, |t, cx| t.attach_text(text, cx)) {
            return;
        }
        self.composer.set_value("", window, cx);
        self.ring.update(cx, ComposerRing::cleared);
        self.autocomplete.picks.clear();
        self.autocomplete_reset();
        self.composer.focus(window, cx);
        self.keep_draft(cx);
        cx.notify();
    }

    /// The client did not take a message: the ring says why.
    fn refused(&self, why: SendRejected, has_text: bool, cx: &mut Context<Self>) -> bool {
        self.ring.update(cx, |r, cx| r.refuse(why, has_text, cx));
        cx.notify();
        false
    }

    /// Gives `typed` back should the outbox refuse it after all.
    fn await_answer(
        &self,
        answer: SendAnswer,
        at: DraftKey,
        typed: Draft,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.spawn_in(window, async move |this, cx| {
            if let Err(why) = answer.await {
                this.update_in(cx, |this, window, cx| {
                    this.give_back(at, typed, why, window, cx);
                })
                .ok();
            }
        })
        .detach();
    }

    /// The GIF that waits to go.
    pub fn gif(&self) -> Option<&Gif> {
        self.gif.as_ref()
    }

    /// A GIF was picked: it waits here for the next message, or goes out at
    /// once when the user set that. Returns whether it went out.
    pub(crate) fn pick_gif(
        &mut self,
        gif: Gif,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !ChatBar::get(cx).send_gifs_at_once {
            self.set_gif(Some(gif), cx);
            return false;
        }
        let url = gif.url.to_string();
        self.send_alone(&url, Some(gif), window, cx, |chat, at, reply, cx| {
            let text = url.clone();
            match reply {
                Some(to) => chat.send_reply(at.session, at.channel, text, to, cx),
                None => chat.send_message(at.session, at.channel, text, cx),
            }
        })
    }

    /// Sends `sticker` at once, as the reply being written if there is one.
    /// What is typed stays. Returns whether it went out.
    pub(crate) fn send_sticker(
        &mut self,
        sticker: &StickerRow,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let id = sticker.id;
        let sent = self.send_alone("", None, window, cx, |chat, at, reply, cx| {
            let sticker = MessageSticker {
                id: Some(id),
                name: sticker.name.to_string(),
            };
            chat.send_sticker(at.session, at.channel, sticker, reply, cx)
        });
        if let Some((session, _)) = self.at.filter(|_| sent) {
            let m = self.models.read(cx);
            let server = m.servers.read(cx).entry(session);
            let owner = server.and_then(|s| Some((s.key.clone(), s.user?)));
            let layout = m.layout.clone();
            if let Some((server, user)) = owner {
                layout.update(cx, |l, _| l.sticker_sent(&server, user, id));
            }
        }
        sent
    }

    /// Sends a message of its own past the text in the box, which stays;
    /// only the reply goes with it. `text` is what the limits count.
    fn send_alone(
        &mut self,
        text: &str,
        gif: Option<Gif>,
        window: &mut Window,
        cx: &mut Context<Self>,
        send: impl FnOnce(
            &dyn ChatActions,
            DraftKey,
            Option<ReplyTo>,
            &mut App,
        ) -> Result<SendAnswer, SendRejected>,
    ) -> bool {
        let Some((session, channel)) = self.at.filter(|_| !self.composer.is_locked()) else {
            return false;
        };
        let may = self.ring.update(cx, |r, cx| r.may_send(text, cx));
        // The ring counts what is typed again.
        self.measure(cx);
        if !may {
            // What was picked is not kept anywhere: say that it did not go.
            self.ring.update(cx, |r, cx| {
                if r.is_slow(cx) {
                    r.hold_back(cx);
                }
            });
            cx.notify();
            return false;
        }
        let reply = self.draft(cx).reply;
        let at = DraftKey { session, channel };
        match send(&*self.chat, at, reply.as_ref().map(|r| r.to), cx) {
            Ok(answer) => {
                let sent = Draft {
                    reply,
                    gif,
                    ..Draft::default()
                };
                self.await_answer(answer, at, sent, window, cx);
                self.cancel_reply(cx);
                true
            }
            Err(why) => self.refused(why, false, cx),
        }
    }

    fn set_gif(&mut self, gif: Option<Gif>, cx: &mut Context<Self>) {
        self.gif = gif;
        self.measure(cx);
        self.keep_draft(cx);
        cx.notify();
    }

    /// Whether `text` is what the box itself put back: not typing.
    pub(super) fn restored(&self, text: &str) -> bool {
        self.restored.as_deref() == Some(text)
    }

    /// The outbox did not take a message the box had let go: it goes back,
    /// in front of anything typed since, to the box or to its conversation's
    /// draft.
    fn give_back(
        &mut self,
        at: DraftKey,
        mut draft: Draft,
        why: SendRejected,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let here = self.at == Some((at.session, at.channel));
        let has_text = !draft.text.trim().is_empty();
        let drafts = self.models.read(cx).drafts.clone();
        let since = if here {
            self.composer.end_composition(window, cx);
            let since = self.draft(cx);
            self.composer.set_value("", window, cx);
            since
        } else {
            drafts.update(cx, |d, _| d.take(at))
        };
        // One GIF to a message: the address of the other joins the text.
        if let (Some(gif), true) = (&draft.gif, since.gif.is_some()) {
            if !draft.text.is_empty() {
                draft.text.push('\n');
            }
            draft.text.push_str(&gif.url);
        }
        draft.gif = since.gif.or(draft.gif);
        // Refused after an earlier one that is still at the front: it goes
        // behind that one, in the order they were sent.
        let earlier = self
            .given_back
            .take()
            .filter(|(key, block)| {
                *key == at
                    && since
                        .text
                        .strip_prefix(block.as_str())
                        .is_some_and(|rest| rest.is_empty() || rest.starts_with('\n'))
            })
            .map_or(0, |(_, block)| block.len());
        let (block, typed_since) = since.text.split_at(earlier);
        let block = match (block.is_empty(), draft.text.is_empty()) {
            (true, _) => std::mem::take(&mut draft.text),
            (false, true) => block.to_owned(),
            (false, false) => format!("{block}\n{}", draft.text),
        };
        self.given_back = Some((at, block.clone()));
        draft.text = block;
        let typed_since = typed_since.trim_start_matches('\n');
        if !typed_since.is_empty() {
            if !draft.text.is_empty() {
                draft.text.push('\n');
            }
            draft.text.push_str(typed_since);
        }
        draft.picks.extend(since.picks);
        draft.reply = since.reply.or(draft.reply);
        if here {
            self.restored = Some(draft.text.clone());
            drafts.update(cx, |d, _| d.set(at, draft));
            self.enter(at.session, at.channel, window, cx);
            self.keep_draft(cx);
            // Deferred: the composer reports the text just put back as a
            // change, which would clear the line.
            let ring = self.ring.clone();
            cx.defer(move |cx| ring.update(cx, |r, cx| r.refuse(why, has_text, cx)));
            cx.notify();
        } else {
            self.chat
                .keep_draft(at.session, at.channel, draft.clone().into(), cx);
            drafts.update(cx, |d, _| d.set(at, draft));
        }
    }
}

impl Render for MessageBox {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let as_file = self.as_file_button(cx);
        let reply = reply_bar(self, cx);
        let gif = gif_chip(self, window, cx);
        let ring = self.ring.read(cx);
        div()
            .flex_none()
            .relative()
            .children(reply)
            .children(gif)
            .children(ring.bar(&self.ring, as_file, cx))
            .child(note_room(&self.room))
            .children(autocomplete_list(
                self,
                (self.list_rows, self.room.get()),
                window.scale_factor(),
                cx,
            ))
    }
}

/// The picked GIF above the composer: a click opens the picker to change
/// it, the cross takes it out.
fn gif_chip(
    of: &MessageBox,
    window: &mut Window,
    cx: &mut Context<MessageBox>,
) -> Option<AnyElement> {
    let gif = of.gif.as_ref()?;
    let (session, _) = of.at?;
    let key = of.models.read(cx).server_key(session, cx).cloned()?;
    let t = *Theme::of(cx);
    let c = t.colors;
    let (w, h) = (120., 90.);
    let picture = thumb(session, &key, &gif.preview, (w, h), "gif-chip", window, cx);
    let change = of.composer.clone();
    let tag = over_picture(div(), cx)
        .absolute()
        .left(px(6.))
        .bottom(px(6.))
        .px(px(5.))
        .rounded(t.radius.sm)
        .text_size(t.text.xs)
        .font_weight(FontWeight::BOLD)
        .child(Text::new(Key::ComposerGif).resolve());
    let remove = pressable_on(div().id("gif-chip-remove"), c.on_fill)
        .debug_selector(|| "gif-chip-remove".into())
        .absolute()
        .top(px(-8.))
        .right(px(-8.))
        .size(px(22.))
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .bg(c.danger_fill)
        .hover(move |s| s.bg(c.danger_fill_hover))
        .text_color(c.on_fill)
        .cursor_pointer()
        .tooltip(tooltip(Text::new(Key::ComposerGifRemove).resolve()))
        .on_click(cx.listener(|this, _, window, cx| {
            cx.stop_propagation();
            this.set_gif(None, cx);
            this.composer.focus(window, cx);
        }))
        .child(icon(IconName::X).size(px(12.)));
    let chip = pressable(div().id("gif-chip"), cx)
        .debug_selector(|| "gif-chip".into())
        .relative()
        .rounded(t.radius.md)
        .w(px(w))
        .h(px(h))
        .cursor_pointer()
        .tooltip(tooltip(Text::new(Key::ComposerGifChange).resolve()))
        .on_click(move |_, window, cx| {
            change.focus(window, cx);
            window.dispatch_action(Box::new(OpenGifs), cx);
        })
        .child(
            div()
                .size_full()
                .rounded(t.radius.md)
                .overflow_hidden()
                .child(picture),
        )
        .child(tag)
        .child(remove);
    Some(
        div()
            .px(t.space.s3)
            .pt(t.space.s3)
            .pb(t.space.s2)
            .rounded_t(t.radius.md)
            .border_1()
            .border_b_0()
            .border_color(c.border)
            .bg(c.bg_tertiary)
            .capture_any_mouse_down(|_, window, _| window.prevent_default())
            .child(chip)
            .into_any_element(),
    )
}

/// The bar above the composer while a reply is written (UI-26): "Replying
/// to name", the @ ON / OFF toggle and the close button.
fn reply_bar(of: &MessageBox, cx: &mut Context<MessageBox>) -> Option<AnyElement> {
    let r = of.replying()?;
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
        owncord_ui::pressable(div().id("reply-ping"), cx)
            .debug_selector(|| "reply-ping".into())
            .px(t.space.s2)
            .rounded(t.radius.sm)
            .cursor_pointer()
            .font_weight(FontWeight::BOLD)
            .text_color(if r.ping { c.accent_text } else { c.text_muted })
            .hover(move |s| s.bg(c.modifier_hover))
            .tooltip(tooltip(Text::new(Key::ReplyPingLabel).resolve()))
            .on_click(move |_, window, cx| {
                drop(me.update(cx, |s, cx| s.toggle_reply_ping(window, cx)));
            })
            .child(Text::new(ping_label).resolve())
    });
    let close = div().debug_selector(|| "reply-cancel".into()).child(
        Button::icon("reply-cancel", IconName::X, Text::new(Key::ReplyCancel))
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
