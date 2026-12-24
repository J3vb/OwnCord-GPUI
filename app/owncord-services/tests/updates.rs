//! When the app looks for a newer version and what "Update now" does, with a
//! host that answers what the test says.

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use gpui::{App, Entity, Task, TestAppContext};
use owncord_client::updater::{Offer, Package, UpdateError, Verdict, Version};
use owncord_services::updates::{Answer, Progress, Ready, UpdateHost, Updates, init_updates};

type Answers<T> = RefCell<VecDeque<Result<T, UpdateError>>>;

/// Answers each question with the next of its list; without one it does not
/// answer.
#[derive(Default)]
struct Host {
    checks: Answers<Verdict>,
    downloads: Answers<Box<dyn Ready>>,
    asked: RefCell<Vec<bool>>,
    may_quit: Cell<bool>,
    restarts: Cell<u32>,
}

impl UpdateHost for Host {
    fn check(&self, asked: bool, cx: &mut App) -> Task<Result<Verdict, UpdateError>> {
        self.asked.borrow_mut().push(asked);
        let next = self.checks.borrow_mut().pop_front();
        next.map_or_else(|| never(cx), Task::ready)
    }

    fn download(
        &self,
        _: Offer,
        progress: Arc<AtomicU64>,
        cx: &mut App,
    ) -> Task<Result<Box<dyn Ready>, UpdateError>> {
        progress.store(5, Ordering::Relaxed);
        let next = self.downloads.borrow_mut().pop_front();
        next.map_or_else(|| never(cx), Task::ready)
    }

    fn may_quit(&self, _: &mut App) -> bool {
        self.may_quit.get()
    }

    fn restart(&self, _: &mut App) {
        self.restarts.set(self.restarts.get() + 1);
    }
}

fn never<T: 'static>(cx: &App) -> Task<T> {
    cx.spawn(async |_| std::future::pending().await)
}

/// A download that installs, or does not, and says that it was asked to.
struct Fake(Arc<AtomicBool>, Result<(), UpdateError>);

impl Ready for Fake {
    fn install(self: Box<Self>) -> Result<(), UpdateError> {
        self.0.store(true, Ordering::Relaxed);
        self.1
    }
}

fn offer(version: &str) -> Offer {
    Offer {
        version: Version::parse(version).unwrap(),
        notes_url: String::new(),
        required: false,
        package: Some(Package {
            url: String::new(),
            size: 10,
            sha256: String::new(),
        }),
        until: 0,
    }
}

fn start(cx: &mut TestAppContext) -> (Rc<Host>, Entity<Updates>) {
    let host = Rc::new(Host::default());
    host.may_quit.set(true);
    let updates = cx.update(|cx| init_updates(host.clone(), cx));
    (host, updates)
}

fn offered(updates: &Entity<Updates>, cx: &mut TestAppContext) -> Option<String> {
    updates.read_with(cx, |u, _| u.offer().map(|o| o.version.to_string()))
}

#[gpui::test]
fn it_looks_soon_after_the_start_then_every_four_hours(cx: &mut TestAppContext) {
    let (host, updates) = start(cx);
    host.checks.borrow_mut().extend([
        Err(UpdateError::Network),
        Ok(Verdict::UpToDate),
        Ok(Verdict::Offer(offer("1.1.0"))),
    ]);
    let after = |secs, cx: &mut TestAppContext| {
        cx.executor().advance_clock(Duration::from_secs(secs));
        cx.run_until_parked();
        host.asked.borrow().len()
    };
    assert_eq!(after(60, cx), 0, "nothing until it is turned on");
    updates.update(cx, |u, cx| u.set_background(true, cx));
    cx.run_until_parked();
    assert_eq!(after(4, cx), 1);
    assert_eq!(after(110, cx), 1);
    assert_eq!(after(200, cx), 2, "a failed one is tried again");
    assert_eq!(after(3 * 60 * 60, cx), 2);
    assert_eq!(offered(&updates, cx), None);
    assert_eq!(after(60 * 60, cx), 3);
    assert_eq!(offered(&updates, cx).as_deref(), Some("1.1.0"));
    updates.update(cx, |u, cx| u.set_background(false, cx));
    assert_eq!(after(24 * 60 * 60, cx), 3, "off is off");
    assert_eq!(*host.asked.borrow(), [false; 3]);
}

#[gpui::test]
fn an_offer_taken_back_goes_unless_the_user_asked_for_it(cx: &mut TestAppContext) {
    for asked in [false, true] {
        let (host, updates) = start(cx);
        let found = || Ok(Verdict::Offer(offer("1.1.0")));
        if asked {
            host.checks.borrow_mut().push_back(found());
            updates.update(cx, |u, cx| u.check_now(cx));
            cx.run_until_parked();
        }
        let rounds = [found(), Ok(Verdict::LaterInRollout)];
        host.checks.borrow_mut().extend(rounds);
        updates.update(cx, |u, cx| u.set_background(true, cx));
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_secs(10 * 60));
        cx.run_until_parked();
        assert_eq!(offered(&updates, cx).as_deref(), Some("1.1.0"));
        cx.executor()
            .advance_clock(Duration::from_secs(4 * 60 * 60));
        cx.run_until_parked();
        assert!(host.checks.borrow().is_empty());
        assert_eq!(offered(&updates, cx).is_some(), asked);
    }
}

#[gpui::test]
fn a_failed_check_takes_nothing_away(cx: &mut TestAppContext) {
    let (host, updates) = start(cx);
    let check = |verdict, cx: &mut TestAppContext| {
        host.checks.borrow_mut().push_back(verdict);
        updates.update(cx, |u, cx| u.check_now(cx));
        cx.run_until_parked();
        updates.read_with(cx, |u, _| u.answer())
    };
    assert_eq!(check(Ok(Verdict::Offer(offer("1.1.0"))), cx), Answer::Done);
    assert_eq!(offered(&updates, cx).as_deref(), Some("1.1.0"));
    let failed = Answer::Failed(UpdateError::Expired);
    assert_eq!(check(Err(UpdateError::Expired), cx), failed);
    assert!(updates.read_with(cx, |u, _| u.overdue()));
    assert_eq!(offered(&updates, cx).as_deref(), Some("1.1.0"));
    assert_eq!(check(Ok(Verdict::UpToDate), cx), Answer::Done);
    assert!(!updates.read_with(cx, |u, _| u.overdue()));
    assert_eq!(offered(&updates, cx), None);
    let waits = Verdict::WaitsForServers {
        offer: offer("2.0.0"),
        servers: vec!["Home".into()],
    };
    check(Ok(waits), cx);
    let servers = updates.read_with(cx, |u, _| u.waits().map(|w| w.servers.clone()));
    assert_eq!(servers, Some(vec!["Home".into()]));
}

#[gpui::test]
fn update_now_installs_only_when_the_app_may_quit(cx: &mut TestAppContext) {
    let (host, updates) = start(cx);
    let installed = Arc::new(AtomicBool::new(false));
    host.may_quit.set(false);
    host.checks
        .borrow_mut()
        .push_back(Ok(Verdict::Offer(offer("1.1.0"))));
    host.downloads
        .borrow_mut()
        .push_back(Ok(Box::new(Fake(Arc::clone(&installed), Ok(())))));
    updates.update(cx, |u, cx| u.check_now(cx));
    cx.run_until_parked();
    updates.update(cx, |u, cx| u.update_now(cx));
    cx.run_until_parked();
    let waiting = |u: &Updates| matches!(u.progress(), Progress::Waiting);
    assert!(updates.read_with(cx, |u, _| waiting(u)));
    assert!(!installed.load(Ordering::Relaxed));
    // Once it may, the same button goes on with what is there.
    host.may_quit.set(true);
    updates.update(cx, |u, cx| u.update_now(cx));
    cx.run_until_parked();
    assert!(installed.load(Ordering::Relaxed));
    assert_eq!(host.restarts.get(), 1);
}

#[gpui::test]
fn a_failed_update_can_be_tried_again_or_closed(cx: &mut TestAppContext) {
    let (host, updates) = start(cx);
    let tried = Arc::new(AtomicBool::new(false));
    let fails = Fake(Arc::clone(&tried), Err(UpdateError::Install));
    host.checks
        .borrow_mut()
        .push_back(Ok(Verdict::Offer(offer("1.1.0"))));
    host.downloads.borrow_mut().extend([
        Err(UpdateError::Damaged),
        Ok(Box::new(fails) as Box<dyn Ready>),
    ]);
    updates.update(cx, |u, cx| u.check_now(cx));
    cx.run_until_parked();
    for why in [UpdateError::Damaged, UpdateError::Install] {
        updates.update(cx, |u, cx| u.update_now(cx));
        cx.run_until_parked();
        let failed = updates.read_with(cx, |u, _| match u.progress() {
            Progress::Failed(e) => Some(*e),
            _ => None,
        });
        assert_eq!(failed, Some(why));
    }
    assert!(tried.load(Ordering::Relaxed));
    assert_eq!(host.restarts.get(), 0);
    updates.update(cx, |u, cx| u.dismiss_failure(cx));
    assert!(updates.read_with(cx, |u, _| matches!(u.progress(), Progress::None)));
    // The next download runs: neither a check nor Dismiss gets in its way.
    updates.update(cx, |u, cx| u.update_now(cx));
    cx.run_until_parked();
    host.checks.borrow_mut().push_back(Ok(Verdict::UpToDate));
    updates.update(cx, |u, cx| {
        assert_eq!(u.progress().received(), Some(5));
        u.dismiss_failure(cx);
        u.check_now(cx);
    });
    cx.run_until_parked();
    assert_eq!(offered(&updates, cx).as_deref(), Some("1.1.0"));
}
