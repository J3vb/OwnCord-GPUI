//! The tags of a forum post (UI-95): under its name in the thread column,
//! and the dialog that changes them, for who may manage the post. Rules and
//! words as the current client's (J3vb/OwnCord
//! `Client/src/features/threads/{threadHeader,ThreadEditDialog}.ts`).

use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyWindowHandle, App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    WeakEntity, Window, div, prelude::FluentBuilder as _,
};
use owncord_client::types::{
    ActionOutcome, ChannelId, ForumBoard, MAX_POST_TAGS, SessionId, TagId, ThreadAction, ThreadRow,
};
use owncord_ui::dialog::{buttons, close_later, error_line, frame, help, present};
use owncord_ui::forum_tag::{tag_chip, tag_labels};
use owncord_ui::{Key, OverlayHost, Text, Theme, Toast, ToastKind};
use owncord_viewmodel::ViewModels;

use super::rename_thread::edit_error;
use super::shell::ServerShell;
use crate::ChatActions;

/// The forum of `row`, when it is a post.
pub(super) fn board_of(
    models: &Entity<ViewModels>,
    row: &ThreadRow,
    cx: &App,
) -> Option<Arc<ForumBoard>> {
    row.post.as_ref()?;
    let tree = models.read(cx).shown_tree().read(cx);
    tree.channel(row.parent)?.forum.clone()
}

/// The names of the tags on `row`.
pub(super) fn labels(models: &Entity<ViewModels>, row: &ThreadRow, cx: &App) -> Vec<SharedString> {
    let (Some(board), Some(post)) = (board_of(models, row, cx), row.post.as_ref()) else {
        return Vec::new();
    };
    tag_labels(&board, &post.tags)
}

/// "Edit tags" over the shell: a refusal shows in place and keeps the picks.
pub(crate) struct PostTagsDialog {
    models: Entity<ViewModels>,
    chat: Rc<dyn ChatActions>,
    host: WeakEntity<OverlayHost>,
    window: AnyWindowHandle,
    session: SessionId,
    forum: ChannelId,
    post: ChannelId,
    /// The tags it had when the dialog opened, of those the forum has.
    before: Vec<TagId>,
    picked: Vec<TagId>,
    error: Option<Text>,
    busy: bool,
    /// The first tag, which has the keyboard at first.
    first: gpui::FocusHandle,
    _tree: gpui::Subscription,
}

impl PostTagsDialog {
    /// Opens the dialog over `shell`'s overlay for the post `row`.
    pub(crate) fn open(
        shell: &ServerShell,
        session: SessionId,
        row: &ThreadRow,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Entity<Self>> {
        let board = board_of(&shell.models, row, cx)?;
        let post = row.post.as_ref()?;
        let before: Vec<TagId> = (board.tags.iter().map(|t| t.id))
            .filter(|id| post.tags.contains(id))
            .collect();
        let (models, host) = (shell.models.clone(), shell.overlay.clone());
        let tree = models.read(cx).shown_tree().clone();
        let handle = window.window_handle();
        let dialog = cx.new(|cx| Self {
            models,
            chat: Rc::clone(&shell.chat),
            host: host.downgrade(),
            window: handle,
            session,
            forum: row.parent,
            post: row.id,
            picked: before.clone(),
            before,
            error: None,
            busy: false,
            first: cx.focus_handle(),
            _tree: cx.observe(&tree, |_, _, cx| cx.notify()),
        });
        present(&host, &dialog, window, cx);
        let first = dialog.read(cx).first.clone();
        window.focus(&first, cx);
        Some(dialog)
    }

    fn board(&self, cx: &App) -> Option<Arc<ForumBoard>> {
        let tree = self.models.read(cx).shown_tree().read(cx);
        tree.channel(self.forum)?.forum.clone()
    }

    /// The picks the forum still has, in its order.
    fn picks(&self, board: Option<&ForumBoard>) -> Vec<TagId> {
        let all = board.into_iter().flat_map(|b| b.tags.iter());
        all.map(|t| t.id)
            .filter(|id| self.picked.contains(id))
            .collect()
    }

    fn toggle(&mut self, tag: TagId, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        match self.picked.iter().position(|t| *t == tag) {
            Some(i) => {
                self.picked.remove(i);
            }
            None => self.picked.push(tag),
        }
        self.error = None;
        cx.notify();
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let picks = self.picks(self.board(cx).as_deref());
        if picks == self.before {
            close_later(&self.host, cx.entity_id(), self.window, cx);
            return;
        }
        self.busy = true;
        self.error = None;
        cx.notify();
        let action = ThreadAction::Update {
            thread: self.post,
            name: None,
            archived: None,
            locked: None,
            auto_archive_minutes: None,
            tags: Some(picks),
        };
        let answer = self.chat.thread_action(self.session, action, cx);
        cx.spawn(async move |me, cx| {
            let outcome = answer.await;
            let told = me.update(cx, |d, cx| d.answered(outcome, cx));
            // The dialog was closed before the answer came.
            if told.is_err()
                && let Some(key) = edit_error(outcome, Key::ThreadEditBadTags)
            {
                cx.update(|cx| Toast::new(ToastKind::Error, Text::new(key)).show(cx));
            }
        })
        .detach();
    }

    fn answered(&mut self, outcome: Option<ActionOutcome>, cx: &mut Context<Self>) {
        self.busy = false;
        match edit_error(outcome, Key::ThreadEditBadTags) {
            None => close_later(&self.host, cx.entity_id(), self.window, cx),
            Some(key) => {
                self.error = Some(Text::new(key));
                cx.notify();
            }
        }
    }
}

impl Render for PostTagsDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *Theme::of(cx);
        let board = self.board(cx);
        let picks = self.picks(board.as_deref());
        let required = board.as_ref().is_some_and(|b| b.require_tag);
        let full = picks.len() >= MAX_POST_TAGS;
        let note = if required {
            Text::new(Key::ForumPostTagsRequired)
        } else {
            Text::new(Key::ForumPostTagsOptional).arg("max", MAX_POST_TAGS.to_string())
        };
        let tags = board.as_ref().map_or(&[][..], |b| &b.tags);
        let chips: Vec<_> = (tags.iter().enumerate())
            .map(|(n, tag)| {
                let (id, on) = (tag.id, picks.contains(&tag.id));
                let off = full && !on;
                tag_chip(&t, format!("post-tags-{}", id.get()), tag, on, off)
                    .when(n == 0, |d| d.track_focus(&self.first))
                    .when(!off, |d| {
                        d.on_click(cx.listener(move |d, _, _, cx| d.toggle(id, cx)))
                    })
            })
            .collect();
        let (cancel, save) = (cx.entity().downgrade(), cx.entity().downgrade());
        let (host, window) = (self.host.clone(), self.window);
        frame(&t, Text::new(Key::PostEditTags))
            .debug_selector(|| "post-tags".into())
            .child(help(&t, note))
            .child(div().flex().flex_wrap().gap(t.space.s2).children(chips))
            .children((self.error.clone()).map(|e| error_line(&t, "post-tags-error", e)))
            .child(buttons(
                &t,
                "post-tags",
                Text::new(Key::PostTagsSave),
                !(required && picks.is_empty()),
                self.busy,
                move |_, cx| {
                    drop(cancel.update(cx, |_, cx| close_later(&host, cx.entity_id(), window, cx)));
                },
                move |_, cx| drop(save.update(cx, |d, cx| d.submit(cx))),
            ))
    }
}
