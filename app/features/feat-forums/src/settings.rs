//! The settings of a forum (UI-94): its tags, whether a post needs one, and
//! when a quiet post is archived. A part of Edit Channel, with a Save of its
//! own. What another manager changes meanwhile is merged into what is
//! written here (`ForumEditor`).
//!
//! The parts and the words are those of J3vb/OwnCord (AGPL-3.0):
//! `Client/src/features/forums/ForumSettingsSection.ts`.

mod view;

use std::rc::Rc;

use gpui::{App, AppContext as _, Context, Entity, FocusHandle, Subscription, Window};
use owncord_client::forums::{ForumSettingsError, MAX_FORUM_TAGS, MAX_TAG_NAME_CHARS};
use owncord_client::types::{ChannelId, SessionId};
use owncord_ui::dialog::tell_if_closed;
use owncord_ui::{FieldEvent, Key, Text, TextField};
use owncord_viewmodel::{ForumEditor, ForumProblem, TagKey, ViewModels};

use crate::ForumActions;

/// The two fields of a tag, and the focus of the buttons that move it: it
/// goes along with the tag.
struct Row {
    key: TagKey,
    up: FocusHandle,
    down: FocusHandle,
    emoji: TextField,
    name: TextField,
    _changes: [Subscription; 2],
}

/// What stands over Save.
enum Line {
    Good(Key),
    Bad(Text),
}

/// The part of Edit Channel for a forum.
pub struct ForumSettingsView {
    models: Entity<ViewModels>,
    actions: Rc<dyn ForumActions>,
    session: SessionId,
    forum: ChannelId,
    editor: ForumEditor,
    rows: Vec<Row>,
    /// Takes the keyboard from a field that goes with its tag, so Escape
    /// still reaches the dialog around this part.
    focus: FocusHandle,
    line: Option<Line>,
    saving: bool,
    /// The changes made here so far.
    edits: u64,
    _tree: Subscription,
}

impl std::fmt::Debug for ForumSettingsView {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ForumSettingsView")
            .field("forum", &self.forum)
            .field("saving", &self.saving)
            .finish_non_exhaustive()
    }
}

fn problem_text(problem: ForumProblem) -> Text {
    match problem {
        ForumProblem::Name(_) => {
            Text::new(Key::ForumTagNameWrong).arg("max", MAX_TAG_NAME_CHARS.to_string())
        }
        ForumProblem::Twice(_) => Text::new(Key::ForumTagTwice),
        ForumProblem::Emoji(_) => Text::new(Key::ForumTagEmojiWrong),
        ForumProblem::TooMany => {
            Text::new(Key::ForumTagsTooMany).arg("max", MAX_FORUM_TAGS.to_string())
        }
        ForumProblem::NothingToPick => Text::new(Key::ForumTagsNone),
    }
}

fn why(e: ForumSettingsError) -> Key {
    match e {
        ForumSettingsError::Forbidden => Key::ForumSettingsForbidden,
        ForumSettingsError::Gone => Key::ForumPostGone,
        ForumSettingsError::Invalid => Key::ForumSettingsRefused,
        ForumSettingsError::RateLimited => Key::ForumPostRateLimited,
        ForumSettingsError::Unconfirmed => Key::ForumSettingsUnconfirmed,
        _ => Key::ForumSettingsFailed,
    }
}

impl ForumSettingsView {
    /// The settings of `forum`; `None` when that is no forum the user sees.
    pub fn open(
        models: &Entity<ViewModels>,
        actions: Rc<dyn ForumActions>,
        (session, forum): (SessionId, ChannelId),
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Entity<Self>> {
        let tree = models.read(cx).shown_tree().clone();
        let board = {
            let t = tree.read(cx);
            let here = t.session() == Some(session);
            t.channel(forum).filter(|_| here)?.forum.clone()?
        };
        let models = models.clone();
        Some(cx.new(|cx| {
            let mut view = Self {
                models,
                actions,
                session,
                forum,
                editor: ForumEditor::new(&board),
                rows: Vec::new(),
                focus: cx.focus_handle(),
                line: None,
                saving: false,
                edits: 0,
                _tree: cx.observe_in(&tree, window, |v: &mut Self, _, window, cx| {
                    v.sync(window, cx);
                }),
            };
            view.write_rows(window, cx);
            view
        }))
    }

    /// `None` with everything saved, else a number that is another one after
    /// every change.
    pub fn unsaved(&self) -> Option<u64> {
        self.editor.is_unsaved().then_some(self.edits)
    }

    /// Takes what the server says of the forum now.
    fn sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let tree = self.models.read(cx).shown_tree().read(cx);
        if tree.session() != Some(self.session) {
            return;
        }
        let Some(board) = tree.channel(self.forum).and_then(|c| c.forum.clone()) else {
            return;
        };
        if self.editor.changed(&board) {
            self.line = Some(Line::Good(Key::ForumSettingsMerged));
        }
        self.write_rows(window, cx);
        cx.notify();
    }

    /// Fields for the tags of the editor, with its texts.
    fn write_rows(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut old = std::mem::take(&mut self.rows);
        let tags = self.editor.tags().to_vec();
        for tag in tags {
            let at = old.iter().position(|r| r.key == tag.key);
            let row = match at {
                Some(at) => old.swap_remove(at),
                None => Self::new_row(tag.key, window, cx),
            };
            for (field, text) in [(&row.name, &tag.name), (&row.emoji, &tag.emoji)] {
                if field.value(cx) != text.as_str() {
                    field.set_value(text.clone(), window, cx);
                }
            }
            self.rows.push(row);
        }
        let gone = |r: &Row| r.emoji.is_focused(window, cx) || r.name.is_focused(window, cx);
        if old.iter().any(gone) {
            window.focus(&self.focus, cx);
        }
    }

    fn new_row(key: TagKey, window: &mut Window, cx: &mut Context<Self>) -> Row {
        let emoji = TextField::new(Text::new(Key::ForumTagEmoji), false, window, cx);
        let name = TextField::new(Text::new(Key::ForumTagName), false, window, cx);
        let changes = [
            emoji.subscribe(window, cx, move |v: &mut Self, ev, window, cx| {
                v.typed(key, ev, window, cx);
            }),
            name.subscribe(window, cx, move |v: &mut Self, ev, window, cx| {
                v.typed(key, ev, window, cx);
            }),
        ];
        Row {
            key,
            up: cx.focus_handle().tab_stop(true),
            down: cx.focus_handle().tab_stop(true),
            emoji,
            name,
            _changes: changes,
        }
    }

    fn typed(&mut self, key: TagKey, ev: FieldEvent, window: &mut Window, cx: &mut Context<Self>) {
        if ev == FieldEvent::Submit {
            self.save(window, cx);
            return;
        }
        let Some(row) = self.rows.iter().find(|r| r.key == key) else {
            return;
        };
        let (name, emoji) = (row.name.value(cx), row.emoji.value(cx));
        let named = self.editor.set_name(key, &name);
        // A text put in by `write_rows` is no change.
        if self.editor.set_emoji(key, &emoji) || named {
            self.edited(cx);
        }
    }

    fn edited(&mut self, cx: &mut Context<Self>) {
        self.line = None;
        self.edits += 1;
        cx.notify();
    }

    fn change(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut ForumEditor),
    ) {
        f(&mut self.editor);
        self.write_rows(window, cx);
        self.edited(cx);
    }

    /// Moves a tag. At an end the button that was pressed is greyed out, so
    /// the keyboard goes to the other one.
    fn shift(&mut self, key: TagKey, up: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.change(window, cx, |e| e.shift(key, up));
        let end = if up {
            self.rows.first()
        } else {
            self.rows.last()
        };
        if let Some(row) = end.filter(|r| r.key == key) {
            let (pressed, other) = if up {
                (&row.up, &row.down)
            } else {
                (&row.down, &row.up)
            };
            if pressed.is_focused(window) {
                window.focus(other, cx);
            }
        }
    }

    fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.change(window, cx, |e| {
            e.add();
        });
        if let Some(row) = self.rows.last() {
            row.name.focus(window, cx);
        }
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        let settings = match self.editor.save() {
            Ok(settings) => settings,
            Err(problem) => {
                let (row, emoji) = match problem {
                    ForumProblem::Name(k) | ForumProblem::Twice(k) => (Some(k), false),
                    ForumProblem::Emoji(k) => (Some(k), true),
                    ForumProblem::TooMany | ForumProblem::NothingToPick => (None, false),
                };
                if let Some(row) = self.rows.iter().find(|r| Some(r.key) == row) {
                    let field = if emoji { &row.emoji } else { &row.name };
                    field.focus(window, cx);
                }
                self.line = Some(Line::Bad(problem_text(problem)));
                cx.notify();
                return;
            }
        };
        self.saving = true;
        self.line = None;
        let answer = (self.actions).save_settings(self.session, self.forum, settings, cx);
        cx.spawn(async move |me, cx| {
            let answer = answer.await;
            let told = me.update(cx, |v, cx| {
                v.saving = false;
                v.line = Some(match answer {
                    Ok(()) => {
                        v.editor.accepted();
                        Line::Good(Key::ForumSettingsSaved)
                    }
                    Err(e) => {
                        // One without an answer may still come as a change.
                        if e != ForumSettingsError::Unconfirmed {
                            v.editor.refused();
                        }
                        Line::Bad(Text::new(why(e)))
                    }
                });
                cx.notify();
            });
            let why = answer.err().map(|e| Text::new(why(e)));
            cx.update(|cx| tell_if_closed(&told, why, cx));
        })
        .detach();
        cx.notify();
    }
}
