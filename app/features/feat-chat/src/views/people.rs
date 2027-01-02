//! What a profile or a person's menu asks of the chat: a mention in the
//! main message box, joining the voice channel somebody is in, and what a
//! moderator can do to them there.

use gpui::{App, Context, WeakEntity, Window};
use owncord_client::types::ChannelId;
use owncord_services::{PeopleChat, Person};
use owncord_ui::MenuItem;
use owncord_viewmodel::autocomplete::{MentionSuggestion, PickedMention};

use super::message_box::MessageBox;
use super::moderator_items::voice_items;
use super::shell::ServerShell;

/// The chat of the main window.
pub(crate) struct ShellPeople(pub(crate) WeakEntity<ServerShell>);

impl PeopleChat for ShellPeople {
    fn can_mention(&self, person: Person, cx: &App) -> bool {
        self.0.upgrade().is_some_and(|s| {
            s.read(cx)
                .input
                .message_box
                .read(cx)
                .can_mention(person, cx)
        })
    }

    fn mention(&self, person: Person, window: &mut Window, cx: &mut App) {
        drop(self.0.update(cx, |s, cx| {
            (s.input.message_box).update(cx, |b, cx| b.mention(person, window, cx));
        }));
    }

    fn join_room(&self, channel: ChannelId, cx: &mut App) {
        drop(
            self.0
                .update(cx, |s, cx| s.click_voice_channel(channel, cx)),
        );
    }

    fn voice_items(&self, person: Person, cx: &App) -> Vec<MenuItem> {
        self.0.upgrade().map_or_else(Vec::new, |s| {
            let shell = s.read(cx);
            voice_items(&shell.models, &shell.chat, person, cx)
        })
    }
}

impl MessageBox {
    fn can_mention(&self, person: Person, _cx: &App) -> bool {
        !self.composer.is_locked()
            && self
                .place()
                .is_some_and(|(session, _)| session == person.session)
    }

    /// Puts `@username` at the caret, sent as that very person.
    fn mention(&mut self, person: Person, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_mention(person, cx) {
            return;
        }
        let m = self.models.read(cx);
        let row = m
            .members_of(person.session, cx)
            .and_then(|l| l.member(person.user));
        let Some(row) = row.map(|r| r.row.clone()) else {
            return;
        };
        let suggestion = MentionSuggestion::User {
            id: person.user,
            token: row.username.clone(),
            label: row.name.clone(),
            role: row.top_role.clone(),
        };
        self.focus_box(window, cx);
        let before = self.composer.text_before_caret(window, cx);
        let apart = before.is_some_and(|b| b.ends_with(|c: char| !c.is_whitespace()));
        let gap = if apart { " " } else { "" };
        let text = format!("{gap}@{} ", suggestion.token());
        if let Some(pick) = PickedMention::of(&suggestion) {
            self.picked(pick);
        }
        self.composer.insert(&text, window, cx);
        cx.notify();
    }
}
