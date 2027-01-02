//! The page of a server that wants a newer app leads to it (UI-130).

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;

use gpui::{App, Task};
use owncord_client::types::{ConnectionState, TerminalReason};
use owncord_client::updater::{Offer, Package, ServerEpoch, UpdateError, Verdict, Version};
use owncord_services::updates::{Ready, UpdateHost, Updates, init_updates};

use super::*;

#[derive(Default)]
struct Host {
    next: RefCell<Option<Verdict>>,
    checks: Cell<u32>,
    downloads: Cell<u32>,
}

impl UpdateHost for Host {
    fn check(&self, _: bool, _: &mut App) -> Task<Result<Verdict, UpdateError>> {
        self.checks.set(self.checks.get() + 1);
        Task::ready(self.next.take().ok_or(UpdateError::Network))
    }

    fn download(
        &self,
        _: Offer,
        _: Arc<AtomicU64>,
        _: &mut App,
    ) -> Task<Result<Box<dyn Ready>, UpdateError>> {
        self.downloads.set(self.downloads.get() + 1);
        Task::ready(Err(UpdateError::Network))
    }

    fn may_quit(&self, _: &mut App) -> bool {
        true
    }

    fn restart(&self, _: &mut App) {}
}

/// The server shown wants a newer app than this one.
fn turned_away(vcx: &mut VisualTestContext, models: &Entity<ViewModels>) {
    let reason = TerminalReason::EpochUnsupported {
        client: 2,
        server: 3,
        min: 3,
    };
    vcx.update(|_, cx| {
        let servers = models.read(cx).servers.clone();
        servers.update(cx, |s, cx| {
            s.set_state(session(), &ConnectionState::Terminal(reason));
            cx.notify();
        });
    });
    vcx.run_until_parked();
}

/// A saved server that does not take the newer version yet.
fn club() -> ServerEpoch {
    ServerEpoch {
        key: "club.example".into(),
        name: "Club".into(),
        epoch: Some(2),
        last_used: None,
    }
}

/// The page says how each check went. Edge case: a newer version that the
/// app cannot install by itself, and that another server does not take yet,
/// still has its page.
#[gpui::test]
fn the_page_says_how_the_check_went(cx: &mut TestAppContext) {
    const PAGE: &str = "https://chat.example/new";
    let (_, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let host = Rc::new(Host::default());
    vcx.update(|_, cx| {
        init_updates(host.clone(), cx).update(cx, |u, cx| u.set_background(true, cx));
    });
    turned_away(&mut vcx, &models);
    assert!(vcx.debug_bounds("ended-UpdatesFailed").is_some());
    *host.next.borrow_mut() = Some(Verdict::UpToDate);
    click(&mut vcx, "ended-update");
    assert!(vcx.debug_bounds("ended-UpdatesUpToDate").is_some());
    *host.next.borrow_mut() = Some(Verdict::Offer(Offer {
        version: Version::new(2, 0, 0),
        notes_url: PAGE.into(),
        notes: String::new(),
        required: false,
        package: None,
        until: 0,
        strangers: vec![club()],
    }));
    click(&mut vcx, "ended-update");
    assert!(vcx.debug_bounds("ended-UpdatesUpToDate").is_none());
    click(&mut vcx, "ended-update");
    assert_eq!(vcx.opened_url().as_deref(), Some(PAGE));
    assert_eq!(host.downloads.get(), 0);
}

/// Edge case: another saved server does not take the newer version yet.
#[gpui::test]
fn a_server_that_wants_a_newer_app_leads_to_it(cx: &mut TestAppContext) {
    let (_, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let host = Rc::new(Host::default());
    let updates = vcx.update(|_, cx| {
        let updates = init_updates(host.clone(), cx);
        updates.update(cx, |u, cx| u.set_background(true, cx));
        updates
    });
    *host.next.borrow_mut() = Some(Verdict::Offer(Offer {
        version: Version::new(2, 0, 0),
        notes_url: String::new(),
        notes: String::new(),
        required: false,
        package: Some(Package {
            url: String::new(),
            size: 1,
            sha256: String::new(),
        }),
        until: 0,
        strangers: vec![club()],
    }));
    turned_away(&mut vcx, &models);
    assert_eq!(host.checks.get(), 1, "asked as the page opened");
    assert!(vcx.update(|_, cx| updates.read(cx).offer().is_some()));
    click(&mut vcx, "ended-update");
    assert_eq!(host.downloads.get(), 1);
    assert!(vcx.update(|_, cx| Updates::global(cx).unwrap().read(cx).offer().is_some()));
}
