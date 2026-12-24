//! What a moderator types for an item: kept until it is sent, also when the
//! item or the center is closed before the answer comes.

use gpui::{App, Context, Entity, Window};
use owncord_ui::toast::{Toast, ToastKind};
use owncord_ui::{ComposerEditor, Text};

use super::list::Drafts;
use super::queue::{Queue, Said};
use super::{ModerationCenter, Tab};

impl ModerationCenter {
    /// The field of `tab` and the item it is for.
    fn note_of<'a>(&'a self, tab: Tab, cx: &'a App) -> (&'a ComposerEditor, Option<&'a str>) {
        match tab {
            Tab::Reports => (&self.note, self.reports.read(cx).open_id()),
            Tab::Appeals => {
                let open = self.appeals.as_ref().and_then(|q| q.read(cx).open_id());
                (&self.decision_note, open)
            }
        }
    }

    /// Keeps what the field of `tab` holds for the open item, so that it is
    /// there when the item is opened again.
    pub(super) fn keep_note(&self, tab: Tab, cx: &mut Context<Self>) {
        let (field, Some(item)) = self.note_of(tab, cx) else {
            return;
        };
        let (text, item) = (field.value(cx).to_string(), item.to_owned());
        let drafts = self.models.read(cx).drafts.clone();
        drafts.update(cx, |d, _| d.keep_note(self.session, &item, text));
    }

    /// Puts what was typed for the open item in the field of `tab`.
    pub(super) fn show_note(&self, tab: Tab, window: &mut Window, cx: &mut Context<Self>) {
        let (field, item) = self.note_of(tab, cx);
        let drafts = self.models.read(cx).drafts.read(cx);
        let kept = item.map_or("", |i| drafts.note(self.session, i)).to_owned();
        let field = field.clone();
        field.set_value("", window, cx);
        if !kept.is_empty() {
            field.insert(&kept, window, cx);
        }
    }

    /// The note in the field of `tab` was sent.
    pub(super) fn clear_note(&self, tab: Tab, window: &mut Window, cx: &mut Context<Self>) {
        let field = self.note_of(tab, cx).0.clone();
        field.set_value("", window, cx);
        self.keep_note(tab, cx);
    }

    /// Sends `write` for the item open in `queue`. The tab shows the answer
    /// while the item is open; after that a note that was sent is forgotten
    /// here, and a refusal is a toast.
    pub(crate) fn send<S: Drafts>(
        &self,
        queue: &Entity<Queue<S>>,
        write: S::Write,
        cx: &mut Context<Self>,
    ) {
        let Some(item) = queue.read(cx).open_id().map(str::to_owned) else {
            return;
        };
        let Some(answer) = queue.update(cx, |q, cx| q.write(write.clone(), cx)) else {
            return;
        };
        let (queue, session) = (queue.downgrade(), self.session);
        let drafts = self.models.read(cx).drafts.clone();
        let kept = S::takes_note(&write).then(|| drafts.read(cx).note(session, &item).to_owned());
        cx.spawn(async move |_, cx| {
            let answer = answer.await;
            cx.update(|cx| match (answer, kept) {
                (Ok(_), Some(text)) => {
                    drafts.update(cx, |d, _| d.note_sent(session, &item, &text));
                }
                (Ok(_), None) => {}
                (Err(e), _) => {
                    let shown = queue.upgrade().is_some_and(|q| shows(q.read(cx), &item));
                    if let Some((key, _)) = S::say(&Said::Refused(write, e)).filter(|_| !shown) {
                        Toast::new(ToastKind::Error, Text::new(key)).show(cx);
                    }
                }
            });
        })
        .detach();
    }
}

/// Whether `queue` itself tells what became of a change to `item`.
fn shows<S: Drafts>(queue: &Queue<S>, item: &str) -> bool {
    queue.denied() || queue.open_id() == Some(item) || matches!(queue.said(), Some(Said::Gone))
}
