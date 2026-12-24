//! The viewer's own note about someone, as a field of the profile. It saves
//! itself a moment after the last key and when the profile closes. What
//! failed is tried again once the server is back.
//!
//! The rules follow J3vb/OwnCord (AGPL-3.0):
//! `Client/src/features/profiles/userNotes.ts`.

use std::rc::Rc;
use std::time::Duration;

use gpui::{
    App, Context, Entity, EventEmitter, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, SharedString, Styled as _, Subscription, Task, Window, div, px,
};
use owncord_client::{MAX_NOTE_CHARS, PrivacyError};
use owncord_services::Person;
use owncord_ui::{
    Button, ButtonKind, ComposerEditor, ComposerEvent, Key, Text, Theme, Toast, ToastKind,
};
use owncord_viewmodel::ViewModels;

use crate::ProfileActions;
use crate::layer::connected;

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
    /// The profile is closed, and whose it was: what is too long is cut, not
    /// kept back.
    closed: Option<SharedString>,
    /// Whether the server was connected when this last looked.
    online: bool,
    /// Saves go out one after the other, the newest text last.
    saving: bool,
    due: Option<Task<()>>,
    reading: Task<()>,
    _subscriptions: [Subscription; 2],
}

impl NoteField {
    pub(crate) fn new(
        models: &Entity<ViewModels>,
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
        let online = connected(models.read(cx), person, cx);
        let (servers, models) = (models.read(cx).servers.clone(), models.downgrade());
        let back = cx.observe_in(&servers, window, move |this, _, window, cx| {
            let now = models.read_with(cx, |m, cx| connected(m, person, cx));
            let before = std::mem::replace(&mut this.online, now.unwrap_or(false));
            if this.online && !before {
                this.again(window, cx);
            }
        });
        let mut this = Self {
            actions,
            person,
            editor,
            saved: String::new(),
            problem: None,
            closed: None,
            online,
            saving: false,
            due: None,
            reading: Task::ready(()),
            _subscriptions: [typed, back],
        };
        this.ask(window, cx);
        this
    }

    /// Asks the server for the note.
    fn ask(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.problem = None;
        let note = self.actions.note(self.person, cx);
        self.reading = cx.spawn_in(window, async move |this, cx| {
            let note = note.await;
            drop(this.update_in(cx, |this, window, cx| this.read(note, window, cx)));
        });
    }

    /// Tries again what failed: reading the note, or saving it.
    fn again(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.problem {
            Some(Key::PersonNoteNotRead) => self.ask(window, cx),
            Some(_) => self.save(cx),
            None => {}
        }
        cx.notify();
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
                        // Nobody sees the line under the field any more.
                        let why = Text::new(Key::PersonNoteLost).arg("name", name);
                        Toast::new(ToastKind::Error, why).show(cx);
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
            let press = cx.listener(|this, (), window, cx| this.again(window, cx));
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
