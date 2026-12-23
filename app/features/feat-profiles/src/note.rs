//! The viewer's own note about someone, as a field of the profile. It saves
//! itself a moment after the last key and when the profile closes.
//!
//! The rules follow J3vb/OwnCord (AGPL-3.0):
//! `Client/src/features/profiles/userNotes.ts`.

use std::rc::Rc;
use std::time::Duration;

use gpui::{
    Context, EventEmitter, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    Styled as _, Subscription, Task, Window, div, px,
};
use owncord_client::{MAX_NOTE_CHARS, PrivacyError};
use owncord_services::Person;
use owncord_ui::{ComposerEditor, ComposerEvent, Key, Text, Theme};

use crate::ProfileActions;

/// The quiet time after the last key before the note is sent.
const SAVE_AFTER: Duration = Duration::from_millis(600);

/// The server took this note.
pub(crate) struct NoteSaved(pub(crate) String);

impl EventEmitter<NoteSaved> for NoteField {}

/// The field.
pub struct NoteField {
    actions: Rc<dyn ProfileActions>,
    person: Person,
    editor: ComposerEditor,
    /// What the server holds, as far as this field knows.
    saved: String,
    /// What went wrong last: reading or saving.
    problem: Option<Key>,
    /// The profile is closed: what is too long is cut, not kept back.
    closed: bool,
    /// Saves go out one after the other, the newest text last.
    saving: bool,
    due: Option<Task<()>>,
    _read: Task<()>,
    _typed: Subscription,
}

impl NoteField {
    pub(crate) fn new(
        actions: Rc<dyn ProfileActions>,
        person: Person,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let editor = ComposerEditor::area(Text::new(Key::PersonNotePlaceholder), 1, 4, window, cx);
        let typed = editor.subscribe(window, cx, |this: &mut Self, ev, _, cx| {
            if matches!(ev, ComposerEvent::Changed) {
                this.changed(cx);
            }
        });
        // Typing over a note that was not read yet would replace it.
        editor.set_locked(true, window, cx);
        let note = actions.note(person, cx);
        let read = cx.spawn_in(window, async move |this, cx| {
            let note = note.await;
            drop(this.update_in(cx, |this, window, cx| this.read(note, window, cx)));
        });
        Self {
            actions,
            person,
            editor,
            saved: String::new(),
            problem: None,
            closed: false,
            saving: false,
            due: None,
            _read: read,
            _typed: typed,
        }
    }

    /// The field itself.
    pub fn editor(&self) -> &ComposerEditor {
        &self.editor
    }

    /// The stored note arrived: it can be changed from now on.
    fn read(
        &mut self,
        note: Result<String, PrivacyError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.notify();
        let Ok(note) = note else {
            self.problem = Some(Key::PersonNoteNotRead);
            return;
        };
        self.editor.set_locked(false, window, cx);
        self.saved.clone_from(&note);
        self.editor.insert(&note, window, cx);
    }

    /// Another field saved `note` about the same person: it shows here too,
    /// unless something else was typed here.
    pub(crate) fn follow(&mut self, note: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving || self.editor.is_locked() || self.unsaved(cx).is_some() {
            return;
        }
        note.clone_into(&mut self.saved);
        self.editor.set_value(note.to_owned(), window, cx);
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        self.due = None;
        if self.unsaved(cx).is_some() {
            self.due = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(SAVE_AFTER).await;
                drop(this.update(cx, |this, cx| this.save(cx)));
            }));
        }
    }

    fn too_long(&self, cx: &gpui::App) -> bool {
        self.editor.value(cx).trim().chars().count() > MAX_NOTE_CHARS
    }

    /// The text to send, `None` when the server has it.
    fn unsaved(&self, cx: &gpui::App) -> Option<String> {
        if self.too_long(cx) && !self.closed {
            return None;
        }
        let value = self.editor.value(cx);
        let text: String = value.trim().chars().take(MAX_NOTE_CHARS).collect();
        (text != self.saved).then_some(text)
    }

    /// Sends what is not saved. The field lives until that is answered,
    /// also when its profile closes.
    fn save(&mut self, cx: &mut Context<Self>) {
        self.due = None;
        if self.saving || self.unsaved(cx).is_none() {
            return;
        }
        self.saving = true;
        let me = cx.entity();
        cx.spawn(async move |_, cx| {
            loop {
                let next = me.update(cx, |this, cx| {
                    let text = this.unsaved(cx)?;
                    let task = this.actions.set_note(this.person, text.clone(), cx);
                    Some((text, task))
                });
                let Some((text, task)) = next else {
                    break;
                };
                let failed = task.await.is_err();
                me.update(cx, |this, cx| {
                    this.problem = failed.then_some(Key::PersonNoteNotSaved);
                    if !failed {
                        cx.emit(NoteSaved(text.clone()));
                        this.saved = text;
                    }
                    cx.notify();
                });
                if failed {
                    break;
                }
            }
            me.update(cx, |this, _| this.saving = false);
        })
        .detach();
    }

    /// The profile closed: what was typed goes out now.
    pub(crate) fn closed(&mut self, cx: &mut Context<Self>) {
        self.closed = true;
        self.save(cx);
    }
}

impl Render for NoteField {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let problem = if self.too_long(cx) {
            Some(Text::new(Key::PersonNoteTooLong).arg("max", MAX_NOTE_CHARS.to_string()))
        } else {
            self.problem.map(Text::new)
        };
        div()
            .debug_selector(|| "profile-note".into())
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(
                div()
                    .min_h(px(48.))
                    .rounded(t.radius.sm)
                    .border_1()
                    .border_dashed()
                    .border_color(c.border_strong)
                    .child(self.editor.render_area_bare("profile-note-field".into())),
            )
            .children(problem.map(|text| {
                div()
                    .debug_selector(|| "profile-note-problem".into())
                    .text_size(t.text.xs)
                    .text_color(c.text_danger)
                    .child(text.resolve())
            }))
    }
}
