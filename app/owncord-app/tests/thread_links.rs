//! Links from outside the app that name a thread or a forum post.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui::{AppContext as _, Entity, TestAppContext};
use owncord_app::desktop::apply;
use owncord_app::desktop::links::{set_jump, watch_pending_links};
use owncord_app::desktop::thread_links::ReadThread;
use owncord_client::platform::{PlatformEvent, deep_link};
use owncord_client::types::{
    ChannelId, DeltaGroup, DeltaKind, JumpLanding, MessageId, Rev, SessionId, ThreadRow,
};
use owncord_viewmodel::{TimeZone, ViewModels, fixtures};

const THREAD: i64 = 50;

fn ch(id: i64) -> ChannelId {
    ChannelId::new(id).unwrap()
}

struct Rig {
    models: Entity<ViewModels>,
    session: SessionId,
    /// The threads the server was asked for.
    reads: Rc<RefCell<Vec<ChannelId>>>,
    jumps: Rc<RefCell<Vec<(ChannelId, MessageId)>>>,
    /// What a read of a thread is answered with.
    landing: Rc<Cell<JumpLanding>>,
}

/// A signed-in app where every read of a thread is answered with `landing`.
fn rig(landing: JumpLanding, cx: &mut TestAppContext) -> Rig {
    let rig = started(landing, cx);
    cx.update(|cx| fixtures::load(&rig.models, rig.session, 5, cx));
    cx.run_until_parked();
    rig
}

/// [`rig`] before anything of the server is there.
fn started(landing: JumpLanding, cx: &mut TestAppContext) -> Rig {
    let session = SessionId::new(1).unwrap();
    let reads = Rc::new(RefCell::new(Vec::new()));
    let jumps = Rc::new(RefCell::new(Vec::new()));
    let (asked, jumped) = (Rc::clone(&reads), Rc::clone(&jumps));
    let landing = Rc::new(Cell::new(landing));
    let answer = Rc::clone(&landing);
    let models = cx.update(|cx| {
        let models = cx.new(|cx| ViewModels::new(cx, TimeZone::UTC, Rc::new(|_| {})));
        set_jump(
            Rc::new(move |_, channel, message, _| {
                jumped.borrow_mut().push((channel, message));
            }),
            cx,
        );
        cx.set_global(ReadThread(Rc::new(move |_, thread, _| {
            asked.borrow_mut().push(thread);
            gpui::Task::ready(answer.get())
        })));
        watch_pending_links(&models, cx).detach();
        models
    });
    cx.run_until_parked();
    Rig {
        models,
        session,
        reads,
        jumps,
        landing,
    }
}

impl Rig {
    fn follow(&self, link: &str, cx: &mut TestAppContext) {
        let link = PlatformEvent::OpenLink(deep_link::parse(link).unwrap());
        cx.update(|cx| apply(link, &self.models, cx));
        cx.run_until_parked();
    }

    /// The thread in `parent` arrives with the deltas.
    fn thread_arrives(&self, rev: u64, parent: i64, cx: &mut TestAppContext) {
        let row = ThreadRow {
            id: ch(THREAD),
            parent: ch(parent),
            name: Arc::from("Map vote"),
            owner: None,
            starter: None,
            archived: true,
            locked: false,
            auto_archive_minutes: 1440,
            message_count: 1,
            last_message_at: None,
            created_at: Arc::from("2026-12-19T09:00:00Z"),
            following: Some(false),
            post: None,
        };
        let threads = vec![Arc::new(row)].into();
        self.apply(rev, vec![DeltaKind::ThreadsChanged { threads }], cx);
    }

    fn apply(&self, rev: u64, kinds: Vec<DeltaKind>, cx: &mut TestAppContext) {
        let group = DeltaGroup::new(self.session, Rev(rev), kinds);
        cx.update(|cx| self.models.update(cx, |m, cx| m.apply_group(group, cx)));
        cx.run_until_parked();
    }

    fn shown(&self, cx: &mut TestAppContext) -> (Option<ChannelId>, Option<ChannelId>) {
        cx.update(|cx| {
            let nav = self.models.read(cx).navigator.read(cx);
            (nav.main_channel(), nav.thread_panel())
        })
    }
}

#[gpui::test]
fn a_link_into_a_known_thread_opens_it_beside_its_channel(cx: &mut TestAppContext) {
    let rig = rig(JumpLanding::Failed, cx);
    rig.thread_arrives(20, fixtures::GENERAL, cx);
    rig.follow("owncord-next://message/50/103", cx);
    assert_eq!(
        rig.shown(cx),
        (Some(ch(fixtures::GENERAL)), Some(ch(THREAD)))
    );
    assert_eq!(
        rig.jumps.borrow().as_slice(),
        [(ch(THREAD), MessageId::new(103).unwrap())]
    );
    assert!(rig.reads.borrow().is_empty());
}

/// A thread no list names is asked for once, and opens when it arrives.
#[gpui::test]
fn a_link_into_an_unknown_thread_reads_it_first(cx: &mut TestAppContext) {
    let rig = rig(JumpLanding::Found, cx);
    rig.follow("owncord-next://message/50/103", cx);
    assert_eq!(rig.reads.borrow().as_slice(), [ch(THREAD)]);
    assert_eq!(rig.shown(cx), (None, None));

    rig.thread_arrives(20, fixtures::GENERAL, cx);
    assert_eq!(
        rig.shown(cx),
        (Some(ch(fixtures::GENERAL)), Some(ch(THREAD)))
    );
    assert_eq!(rig.jumps.borrow().len(), 1);
    assert_eq!(rig.reads.borrow().len(), 1);
}

/// A thread that is not there, or whose channel this user does not see,
/// moves nothing, and the link does not open by itself later.
#[gpui::test]
fn a_link_to_a_thread_that_is_gone_moves_nothing(cx: &mut TestAppContext) {
    let gone = rig(JumpLanding::Gone, cx);
    gone.follow("owncord-next://message/50/103", cx);
    gone.thread_arrives(20, fixtures::GENERAL, cx);
    assert_eq!(gone.shown(cx), (None, None));

    gone.thread_arrives(21, 9_999, cx);
    gone.follow("owncord-next://message/50/103", cx);
    assert_eq!(gone.shown(cx), (None, None));
    assert!(gone.jumps.borrow().is_empty());
}

/// The connection is down while the link is clicked: it asks again and opens
/// once the thread can be read. Edge case: it never can, and the link stops
/// waiting after its time.
#[gpui::test]
fn a_link_to_a_thread_that_cannot_be_read_yet_asks_again(cx: &mut TestAppContext) {
    let rig = rig(JumpLanding::Failed, cx);
    let wait = |secs, cx: &mut TestAppContext| {
        cx.executor().advance_clock(Duration::from_secs(secs));
        cx.run_until_parked();
    };
    rig.follow("owncord-next://message/50/103", cx);
    assert_eq!(rig.reads.borrow().len(), 1);
    rig.landing.set(JumpLanding::Found);
    wait(5, cx);
    assert_eq!(rig.reads.borrow().len(), 2);
    rig.thread_arrives(20, fixtures::GENERAL, cx);
    assert_eq!(rig.shown(cx).1, Some(ch(THREAD)));

    rig.landing.set(JumpLanding::Failed);
    rig.follow("owncord-next://message/51/104", cx);
    for _ in 0..30 {
        wait(5, cx);
    }
    let asked = rig.reads.borrow().len();
    assert!((3..=15).contains(&asked), "{asked}");
    rig.landing.set(JumpLanding::Found);
    wait(60, cx);
    assert_eq!(rig.reads.borrow().len(), asked, "given up");
}

/// A notice of the last run starts the app: until the server's lists are here
/// only the channels of that run show, and they hold no direct messages. The
/// link waits and opens then; one that no list names is asked for only then.
#[gpui::test]
fn a_link_waits_for_the_servers_own_lists(cx: &mut TestAppContext) {
    for known in [true, false] {
        let rig = started(JumpLanding::Gone, cx);
        cx.update(|cx| {
            rig.models.update(cx, |m, cx| {
                let server = "chat.example:8443";
                (m.servers).update(cx, |s, _| s.signed_in(server, server, rig.session));
                (m.navigator).update(cx, |n, _| n.open_server(rig.session));
            });
        });
        let channels = fixtures::channels();
        rig.apply(1, vec![DeltaKind::ChannelTreeChanged { channels }], cx);
        rig.follow("owncord-next://message/60/104", cx);
        assert!(rig.reads.borrow().is_empty());

        let lists = fixtures::ready(rig.session, 5).deltas.into_iter();
        let mut lists: Vec<DeltaKind> = lists.map(|d| d.kind).collect();
        if known {
            let dms = vec![fixtures::dm(60, "fox", 2, "hi")].into();
            lists.push(DeltaKind::DmsChanged { dms });
        }
        rig.apply(2, lists, cx);
        let jumps = rig.jumps.borrow().len();
        let asked = rig.reads.borrow().len();
        assert_eq!((jumps, asked), if known { (1, 0) } else { (0, 1) });
    }
}
