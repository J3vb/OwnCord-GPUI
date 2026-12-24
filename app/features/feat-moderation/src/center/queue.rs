//! What the two tabs of the Moderation Center share: a filtered list, the
//! one item open beside it, and one change at a time.
//!
//! The server is always asked again: after a change, whatever its answer,
//! and when the server says that a queue moved. A late answer to an older
//! question is dropped. Nothing outlives the entity: it holds the only copy
//! of the reports, the notes and the names.

use std::rc::Rc;
use std::sync::Arc;

use futures_util::FutureExt as _;
use gpui::{Context, EventEmitter, Task};
use owncord_client::moderation::{Answer, ModerationApi, ModerationError};

use crate::ModerationActions;
use crate::actions::ask;

/// One tab's items and what a moderator does with them.
pub trait Source: Sized + 'static {
    /// Which items to list.
    type Filter: Copy + Eq + Default + Send + 'static;
    /// A row of the list.
    type Row: Send + 'static;
    /// The open item.
    type Detail: Send + 'static;
    /// A change to the open item.
    type Write: Clone + Send + 'static;
    /// What the server says about a change that worked.
    type Done: Copy + Send + 'static;

    /// Reads the list.
    fn list(api: &dyn ModerationApi, filter: Self::Filter) -> Answer<'_, Vec<Self::Row>>;
    /// Reads one item.
    fn detail(api: &dyn ModerationApi, id: String) -> Answer<'_, Self::Detail>;
    /// Sends one change.
    fn send(api: &dyn ModerationApi, id: String, write: Self::Write) -> Answer<'_, Self::Done>;
    /// A row's id.
    fn id(row: &Self::Row) -> &str;
    /// Whether `error` is about this change alone. Otherwise a missing right
    /// ends the whole center, and "not there" closes the item.
    fn answers_only(write: &Self::Write, error: ModerationError) -> bool;
}

/// Something read from the server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Load<T> {
    /// On its way, with nothing older to show.
    Loading,
    /// Here; it may be read again meanwhile.
    Ready(T),
    /// It could not be read.
    Failed,
}

impl<T> Load<T> {
    /// What was read.
    pub fn ready(&self) -> Option<&T> {
        match self {
            Self::Ready(t) => Some(t),
            Self::Loading | Self::Failed => None,
        }
    }
}

/// What the tab last had to say. A new change or another item replaces it.
#[derive(Clone)]
pub enum Said<S: Source> {
    /// A change worked.
    Done(S::Write, S::Done),
    /// A change was refused, or its answer never came.
    Refused(S::Write, ModerationError),
    /// The item that was open does not exist any more.
    Gone,
    /// The user is part of the case, so it does not open for them.
    OwnCase,
}

/// What the screen around the tab has to do.
pub enum QueueEvent<S: Source> {
    /// Another item is open, or none: what was typed belongs to the old one.
    Moved,
    /// This change worked: its fields are empty again.
    Done(S::Write),
    /// The user may not moderate any more: everything was dropped.
    Denied,
}

struct Open<S: Source> {
    id: String,
    detail: Load<Rc<S::Detail>>,
}

/// How far a change is.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Writing {
    No,
    /// Sent, without an answer yet.
    Sent,
    /// Answered; the item is read again before the next one.
    Reading,
}

/// One tab.
pub struct Queue<S: Source> {
    api: Arc<dyn ModerationApi>,
    actions: Rc<dyn ModerationActions>,
    filter: S::Filter,
    rows: Load<Vec<S::Row>>,
    open: Option<Open<S>>,
    said: Option<Said<S>>,
    denied: bool,
    /// The last read of the list failed; `rows` is what it was before.
    stale: bool,
    writing: Writing,
    /// The read on its way; dropping it drops its answer.
    list_read: Option<Task<()>>,
    /// The queue moved while the list was read: read it once more.
    list_again: bool,
    detail_read: Option<Task<()>>,
}

impl<S: Source> EventEmitter<QueueEvent<S>> for Queue<S> {}

impl<S: Source> Queue<S> {
    /// The tab; it reads its list at once.
    pub fn new(
        api: Arc<dyn ModerationApi>,
        actions: Rc<dyn ModerationActions>,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut this = Self {
            api,
            actions,
            filter: S::Filter::default(),
            rows: Load::Loading,
            open: None,
            said: None,
            denied: false,
            stale: false,
            writing: Writing::No,
            list_read: None,
            list_again: false,
            detail_read: None,
        };
        this.read_list(cx);
        this
    }

    /// The filter in use.
    pub fn filter(&self) -> S::Filter {
        self.filter
    }

    /// The list.
    pub fn rows(&self) -> &Load<Vec<S::Row>> {
        &self.rows
    }

    /// The id of the open item.
    pub fn open_id(&self) -> Option<&str> {
        self.open.as_ref().map(|o| o.id.as_str())
    }

    /// The open item.
    pub fn detail(&self) -> Option<&Load<Rc<S::Detail>>> {
        self.open.as_ref().map(|o| &o.detail)
    }

    /// The last answer.
    pub fn said(&self) -> Option<&Said<S>> {
        self.said.as_ref()
    }

    /// Whether the user lost the right to moderate.
    pub fn denied(&self) -> bool {
        self.denied
    }

    /// Whether a change is on its way; the next one waits for it.
    pub fn writing(&self) -> bool {
        self.writing != Writing::No
    }

    /// Whether the list may be out of date: it could not be read again.
    pub fn stale(&self) -> bool {
        self.stale
    }

    /// Whether the open item is not in the list beside it.
    pub fn outside_list(&self) -> bool {
        match (&self.open, &self.rows) {
            (Some(open), Load::Ready(rows)) => !rows.iter().any(|r| S::id(r) == open.id),
            _ => false,
        }
    }

    /// Lists by `filter`.
    pub fn set_filter(&mut self, filter: S::Filter, cx: &mut Context<Self>) {
        if self.filter == filter || self.denied {
            return;
        }
        self.filter = filter;
        self.rows = Load::Loading;
        self.stale = false;
        self.list_read = None;
        self.read_list(cx);
    }

    /// Asks for the list again after it failed.
    pub fn retry_list(&mut self, cx: &mut Context<Self>) {
        if self.rows.ready().is_none() {
            self.rows = Load::Loading;
        }
        self.read_list(cx);
    }

    /// Asks for the open item again after it failed.
    pub fn retry_detail(&mut self, cx: &mut Context<Self>) {
        if let Some(open) = &mut self.open {
            open.detail = Load::Loading;
            self.read_detail(cx);
        }
    }

    /// The queue moved on the server, or a frame may have been missed.
    pub fn moved(&mut self, cx: &mut Context<Self>) {
        self.read_list(cx);
        // A change on its way reads the item itself when it is answered.
        if self.writing != Writing::Sent {
            self.read_detail(cx);
        }
    }

    /// Opens the item `id`, in the list or not. It stays open when it leaves
    /// the list: something may be half written for it.
    pub fn open(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.denied || self.open_id() == Some(id) {
            return;
        }
        self.said = None;
        self.open = Some(Open {
            id: id.to_owned(),
            detail: Load::Loading,
        });
        cx.emit(QueueEvent::Moved);
        self.read_detail(cx);
    }

    /// Closes the open item.
    pub fn close(&mut self, cx: &mut Context<Self>) {
        self.close_saying(None, cx);
    }

    fn close_saying(&mut self, said: Option<Said<S>>, cx: &mut Context<Self>) {
        if self.open.take().is_none() {
            return;
        }
        self.detail_read = None;
        self.said = said;
        cx.emit(QueueEvent::Moved);
        cx.notify();
    }

    /// The user may not moderate any more: nothing they held stays.
    pub fn deny(&mut self, cx: &mut Context<Self>) {
        if self.denied {
            return;
        }
        self.denied = true;
        self.rows = Load::Ready(Vec::new());
        self.open = None;
        self.said = None;
        self.writing = Writing::No;
        self.list_read = None;
        self.detail_read = None;
        cx.emit(QueueEvent::Moved);
        cx.emit(QueueEvent::Denied);
        cx.notify();
    }

    fn read_list(&mut self, cx: &mut Context<Self>) {
        if self.denied {
            return;
        }
        if self.list_read.is_some() {
            self.list_again = true;
            return;
        }
        self.list_again = false;
        let (api, filter) = (Arc::clone(&self.api), self.filter);
        let answer = ask(
            &*self.actions,
            async move { S::list(&*api, filter).await },
            cx,
        );
        self.list_read = Some(cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| this.list_came(answer, cx)).ok();
        }));
        cx.notify();
    }

    fn list_came(&mut self, answer: Result<Vec<S::Row>, ModerationError>, cx: &mut Context<Self>) {
        self.list_read = None;
        match answer {
            Ok(rows) => {
                self.rows = Load::Ready(rows);
                self.stale = false;
            }
            Err(ModerationError::Forbidden) => return self.deny(cx),
            Err(_) if self.rows.ready().is_some() => self.stale = true,
            Err(_) => self.rows = Load::Failed,
        }
        if self.list_again {
            self.read_list(cx);
        }
        cx.notify();
    }

    fn read_detail(&mut self, cx: &mut Context<Self>) {
        let Some(open) = &self.open else { return };
        let (api, id) = (Arc::clone(&self.api), open.id.clone());
        let answer = ask(
            &*self.actions,
            async move { S::detail(&*api, id).await },
            cx,
        );
        self.detail_read = Some(cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| this.detail_came(answer, cx))
                .ok();
        }));
        cx.notify();
    }

    fn detail_came(&mut self, answer: Result<S::Detail, ModerationError>, cx: &mut Context<Self>) {
        self.detail_read = None;
        if self.writing == Writing::Reading {
            self.writing = Writing::No;
        }
        let Some(open) = &mut self.open else { return };
        match answer {
            Ok(detail) => open.detail = Load::Ready(Rc::new(detail)),
            Err(ModerationError::Forbidden) => self.deny(cx),
            Err(ModerationError::OwnCase) => self.close_saying(Some(Said::OwnCase), cx),
            Err(ModerationError::Gone) => self.gone(cx),
            // An older copy of the item is not left standing as the current one.
            Err(_) => open.detail = Load::Failed,
        }
        cx.notify();
    }

    fn gone(&mut self, cx: &mut Context<Self>) {
        self.close_saying(Some(Said::Gone), cx);
        self.read_list(cx);
    }

    /// Sends `write` for the open item; one at a time. The request goes on
    /// when the screen closes. Its answer, or `None` when nothing was sent.
    pub fn write(
        &mut self,
        write: S::Write,
        cx: &mut Context<Self>,
    ) -> Option<impl Future<Output = Result<S::Done, ModerationError>> + use<S>> {
        if self.writing() || self.denied {
            return None;
        }
        let id = self.open_id()?.to_owned();
        self.writing = Writing::Sent;
        self.said = None;
        let answer = {
            let (api, id, write) = (Arc::clone(&self.api), id.clone(), write.clone());
            ask(
                &*self.actions,
                async move { S::send(&*api, id, write).await },
                cx,
            )
            .shared()
        };
        let told = answer.clone();
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| this.written(&id, write, answer, cx))
                .ok();
        })
        .detach();
        cx.notify();
        Some(told)
    }

    fn written(
        &mut self,
        id: &str,
        write: S::Write,
        answer: Result<S::Done, ModerationError>,
        cx: &mut Context<Self>,
    ) {
        if self.denied {
            return;
        }
        let here = self.open_id() == Some(id);
        self.writing = if here { Writing::Reading } else { Writing::No };
        match answer {
            Ok(done) if here => {
                cx.emit(QueueEvent::Done(write.clone()));
                self.said = Some(Said::Done(write, done));
            }
            Ok(_) => {}
            Err(e) if !S::answers_only(&write, e) && e == ModerationError::Forbidden => {
                return self.deny(cx);
            }
            Err(e) if here && !S::answers_only(&write, e) && e == ModerationError::Gone => {
                self.writing = Writing::No;
                return self.gone(cx);
            }
            Err(e) if here => self.said = Some(Said::Refused(write, e)),
            Err(_) => {}
        }
        self.read_list(cx);
        self.read_detail(cx);
    }
}
