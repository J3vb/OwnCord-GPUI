//! The viewer's own note about someone, as a field of the profile. It saves
//! itself a moment after the last key and when the profile closes. What
//! failed is tried again once the server is back.
//!
//! The rules follow J3vb/OwnCord (AGPL-3.0):
//! `Client/src/features/profiles/userNotes.ts`.

use std::rc::Rc;
use std::time::Duration;

use gpui::{
    App, Context, EventEmitter, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    SharedString, Styled as _, Subscription, Task, Window, div, px,
};
use owncord_client::{MAX_NOTE_CHARS, PrivacyError};
use owncord_services::Person;
use owncord_ui::{
    Button, ButtonKind, ComposerEditor, ComposerEvent, Key, Text, Theme, Toast, ToastKind,
};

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
    /// Whether it stands beside a direct message: a filled box there, a
    /// dashed one on a card.
    docked: bool,
    editor: ComposerEditor,
    /// What the server holds, as far as this field knows.
    saved: String,
    /// What went wrong last: reading or saving.
    problem: Option<Key>,
    /// Whose profile closed: what is too long is cut, not kept back, and a
    /// save that fails is told in a toast.
    closed: Option<SharedString>,
    /// Saves go out one after the other, the newest text last.
    saving: bool,
    due: Option<Task<()>>,
    /// The last read; a save or another field's note replaces its answer.
    reading: Option<Task<()>>,
    _typed: Subscription,
}

impl NoteField {
    pub(crate) fn new(
        actions: Rc<dyn ProfileActions>,
        person: Person,
        docked: bool,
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
        let mut this = Self {
            actions,
            person,
            docked,
            editor,
            saved: String::new(),
            problem: None,
            closed: None,
            saving: false,
            due: None,
            reading: None,
            _typed: typed,
        };
        this.ask(window, cx);
        this
    }

    /// The field itself.
    pub fn editor(&self) -> &ComposerEditor {
        &self.editor
    }

    /// Asks the server for the note, for the first time or once more: it may
    /// have changed on another device, or the last read failed. Not while a
    /// save is under way: the answer could be from before it. What the server
    /// did not take goes out first.
    pub(crate) fn ask(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.problem == Some(Key::PersonNoteNotSaved) {
            self.save(cx);
        }
        if self.saving {
            return;
        }
        let note = self.actions.note(self.person, cx);
        self.reading = Some(cx.spawn_in(window, async move |this, cx| {
            let note = note.await;
            drop(this.update_in(cx, |this, window, cx| this.read(note, window, cx)));
        }));
    }

    /// The stored note arrived: it can be changed from now on. What was
    /// typed over an earlier one stays.
    fn read(
        &mut self,
        note: Result<String, PrivacyError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let first = self.editor.is_locked();
        let Ok(note) = note else {
            // With an earlier note there the field is as good as before.
            if first {
                self.problem = Some(Key::PersonNoteNotRead);
                cx.notify();
            }
            return;
        };
        if !first && self.typed(cx) {
            return;
        }
        cx.notify();
        self.problem = None;
        self.editor.set_locked(false, window, cx);
        if note == self.saved {
            return;
        }
        self.saved.clone_from(&note);
        if first {
            self.editor.insert(&note, window, cx);
        } else {
            self.editor.set_value(note, window, cx);
        }
    }

    /// Whether the field holds something the server may not have.
    fn typed(&self, cx: &gpui::App) -> bool {
        self.saving
            || self.editor.is_composing(cx)
            || self.editor.value(cx).trim() != self.saved.trim()
    }

    /// Another field saved `note` about the same person: it shows here too,
    /// unless something else was typed here.
    pub(crate) fn follow(&mut self, note: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.editor.is_locked() || self.typed(cx) {
            return;
        }
        self.reading = None;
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

    fn too_long(&self, cx: &App) -> bool {
        self.editor.value(cx).trim().chars().count() > MAX_NOTE_CHARS
    }

    /// The text to send, `None` when the server has it.
    fn unsaved(&self, cx: &App) -> Option<String> {
        if self.too_long(cx) && self.closed.is_none() {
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
        self.reading = None;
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
                    } else if let Some(name) = this.closed.clone() {
                        let words = Text::new(Key::PersonNoteLost).arg("name", name);
                        Toast::new(ToastKind::Error, words).show(cx);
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

    /// The profile of `name` closed: what was typed goes out now.
    pub(crate) fn closed(&mut self, name: SharedString, cx: &mut Context<Self>) {
        self.closed = Some(name);
        self.save(cx);
    }
}

impl Render for NoteField {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let too_long = self.too_long(cx);
        let problem = if too_long {
            Some(Text::new(Key::PersonNoteTooLong).arg("max", MAX_NOTE_CHARS.to_string()))
        } else {
            self.problem.map(Text::new)
        };
        let retry = || {
            let press = cx.listener(|this, (), window, cx| this.ask(window, cx));
            let button = Button::new(
                "profile-note-retry",
                ButtonKind::Secondary,
                Text::new(Key::PrivacyRetry),
            );
            div()
                .debug_selector(|| "profile-note-retry".into())
                .flex_none()
                .child(
                    button
                        .small()
                        .on_click(move |window, cx| press(&(), window, cx)),
                )
        };
        div()
            .debug_selector(|| "profile-note".into())
            .flex()
            .flex_col()
            .gap(px(4.))
            .child({
                let field = div().min_h(px(48.)).rounded(t.radius.sm);
                let field = if self.docked {
                    field.bg(c.bg_primary)
                } else {
                    (field.border_1().border_dashed()).border_color(c.border_control)
                };
                field.child(self.editor.render_area_bare("profile-note-field".into()))
            })
            .children(problem.map(|text| {
                div()
                    .debug_selector(|| "profile-note-problem".into())
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .text_size(t.text.xs)
                    .text_color(c.text_danger)
                    .child(div().flex_1().min_w_0().child(text.resolve()))
                    .children((!too_long).then(retry))
            }))
    }
}
