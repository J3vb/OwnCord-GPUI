//! The people the tab lists, kept until something they show changes: the tab
//! is drawn again for every key, wheel step and caret blink in the window.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gpui::{App, SharedString};
use owncord_client::types::{SessionId, UserId};
use owncord_ui::{ListFocus, VirtualRows};
use owncord_viewmodel::ViewModels;

use super::super::direct::DirectDock;
use super::{PeopleFilter, Person, count, people, shown};

/// The tab's rows in the dock.
pub(in super::super) struct PeopleList {
    pub(super) rows: VirtualRows<UserId>,
    pub(super) keys: ListFocus<UserId>,
    kept: RefCell<Option<Kept>>,
    /// Times everybody was gone through (tests).
    reads: Cell<usize>,
}

impl PeopleList {
    pub(in super::super) fn new(cx: &App) -> Self {
        Self {
            rows: VirtualRows::new(),
            keys: ListFocus::new(cx),
            kept: RefCell::default(),
            reads: Cell::default(),
        }
    }

    /// The members changed.
    pub(in super::super) fn forget(&self) {
        self.kept.take();
    }
}

/// What the rows show besides the members themselves.
#[derive(PartialEq, Eq)]
pub(super) struct Around {
    pub(super) session: SessionId,
    pub(super) me: Option<UserId>,
    /// Whom the viewer blocked, by id.
    pub(super) blocked: Vec<UserId>,
}

impl Around {
    fn now(m: &ViewModels, session: SessionId, cx: &App) -> Self {
        Self {
            session,
            me: m.servers.read(cx).user(session),
            blocked: m.blocks.read(cx).users(session).to_vec(),
        }
    }
}

/// The tab as shown: how many each chip stands for, and the rows.
#[derive(Clone)]
pub(super) struct Listed {
    pub(super) counts: [usize; 2],
    pub(super) rows: Rc<Vec<Person>>,
}

struct Kept {
    around: Around,
    everyone: Vec<Person>,
    filter: PeopleFilter,
    query: SharedString,
    listed: Listed,
}

fn rows(everyone: &[Person], filter: PeopleFilter, query: &str) -> Rc<Vec<Person>> {
    let shown = shown(everyone, filter, query);
    Rc::new(shown.into_iter().cloned().collect())
}

impl DirectDock {
    /// The people of `session` that the chip and the search show.
    pub(super) fn people_listed(&self, session: SessionId, cx: &App) -> Listed {
        let m = self.models.read(cx);
        let (filter, query) = (self.people_filter, self.people_search.value(cx));
        let around = Around::now(m, session, cx);
        let mut kept = self.people.kept.borrow_mut();
        if let Some(kept) = kept.as_mut().filter(|k| k.around == around) {
            if kept.filter != filter || kept.query != query {
                kept.listed.rows = rows(&kept.everyone, filter, &query);
                (kept.filter, kept.query) = (filter, query);
            }
            return kept.listed.clone();
        }
        self.people.reads.set(self.people.reads.get() + 1);
        let everyone = people(m, &around, cx);
        let listed = Listed {
            counts: PeopleFilter::ALL.map(|f| count(&everyone, f)),
            rows: rows(&everyone, filter, &query),
        };
        *kept = Some(Kept {
            around,
            everyone,
            filter,
            query,
            listed: listed.clone(),
        });
        listed
    }

    /// How often the People tab went through all members (tests).
    pub fn people_reads(&self) -> usize {
        self.people.reads.get()
    }
}
