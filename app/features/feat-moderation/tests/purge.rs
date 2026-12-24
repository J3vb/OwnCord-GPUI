//! Deleting a channel's newest messages.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

mod common;

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use common::members::FakeMembers;
use feat_moderation::{MemberActions, PurgeDialog, Purged, StandingActions};
use gpui::{
    App, AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, Styled as _,
    Task, TestAppContext, VisualTestContext, Window, div, px, size,
};
use owncord_client::account::BoxFuture;
use owncord_client::member_actions::MemberApi;
use owncord_client::moderation::ModerationError;
use owncord_client::standing::StandingApi;
use owncord_client::types::{ChannelId, SessionId};
use owncord_ui::OverlayHost;
use owncord_ui::toast::Toasts;
use owncord_viewmodel::fixtures;

/// The calls, which take a second to be answered.
struct Around(RefCell<Option<Arc<FakeMembers>>>);

impl StandingActions for Around {
    fn standing(&self, session: SessionId, _: &mut App) -> Option<Arc<dyn StandingApi>> {
        fixtures::here(session);
        None
    }
    fn run(&self, work: BoxFuture<'static, ()>, cx: &mut App) -> Task<()> {
        let run = cx.background_executor().clone();
        run.clone().spawn(async move {
            run.timer(Duration::from_secs(1)).await;
            work.await;
        })
    }
}

impl MemberActions for Around {
    fn members(&self, session: SessionId, _: &mut App) -> Option<Arc<dyn MemberApi>> {
        fixtures::here(session);
        Some(self.0.borrow().clone()? as Arc<dyn MemberApi>)
    }
}

struct Host(Entity<OverlayHost>);

impl Render for Host {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let toasts = Toasts::global(cx);
        div().size_full().child(self.0.clone()).children(toasts)
    }
}

struct Screen {
    api: Arc<FakeMembers>,
    actions: Rc<dyn MemberActions>,
    overlay: Entity<OverlayHost>,
    vcx: VisualTestContext,
}

fn session() -> SessionId {
    SessionId::new(1).unwrap()
}

fn screen(cx: &mut TestAppContext) -> Screen {
    owncord_ui::testing::init(cx);
    fixtures::shows(session());
    let api = Arc::new(FakeMembers::default());
    let actions = Rc::new(Around(RefCell::new(Some(Arc::clone(&api)))));
    let (host, _, vcx) = owncord_ui::testing::open_window(cx, size(px(900.), px(800.)), |_, cx| {
        let overlay = cx.new(OverlayHost::new);
        cx.new(|_| Host(overlay))
    });
    let overlay = host.read_with(&vcx, |h, _| h.0.clone());
    Screen {
        api,
        actions,
        overlay,
        vcx,
    }
}

impl Screen {
    fn shows(&mut self, name: &'static str) -> bool {
        self.vcx.run_until_parked();
        self.vcx.debug_bounds(name).is_some()
    }

    fn click(&mut self, name: &'static str) {
        self.vcx.run_until_parked();
        let b = (self.vcx.debug_bounds(name)).unwrap_or_else(|| panic!("{name} was not drawn"));
        self.vcx.simulate_click(b.center(), gpui::Modifiers::none());
        self.vcx.run_until_parked();
    }

    fn toasts(&mut self) -> usize {
        self.vcx.update(|_, cx| owncord_ui::toast::shown(cx).len())
    }

    fn answered(&mut self) {
        self.vcx
            .background_executor
            .advance_clock(Duration::from_secs(1));
        self.vcx.run_until_parked();
    }

    fn purge(&mut self) {
        let (host, actions) = (self.overlay.clone(), Rc::clone(&self.actions));
        let of = Purged {
            session: session(),
            channel: ChannelId::new(5).unwrap(),
            name: "#games".into(),
        };
        self.vcx
            .update(|w, cx| PurgeDialog::open(&host, actions, of, w, cx));
        self.vcx.run_until_parked();
    }
}

/// Edge case: the number is none the server takes, and Enter alone never
/// deletes.
#[gpui::test]
fn a_purge_takes_a_number_in_reach_and_only_its_button(cx: &mut TestAppContext) {
    let mut s = screen(cx);
    s.purge();
    s.vcx.simulate_keystrokes("enter");
    assert!(s.api.calls().is_empty());
    for bad in ["0", "101", "ten"] {
        s.vcx.simulate_input(bad);
        s.click("mod-purge-confirm");
        assert!(
            s.shows("mod-purge-error") && s.api.calls().is_empty(),
            "{bad}"
        );
        s.click("mod-purge-count");
        s.vcx.simulate_keystrokes("ctrl-a");
    }
    s.vcx.simulate_input("20");
    assert!(!s.shows("mod-purge-error"));
    s.api.refuse(Some(ModerationError::Unconfirmed));
    s.click("mod-purge-confirm");
    s.answered();
    assert!(s.shows("mod-purge") && s.shows("mod-purge-error"));
    s.api.refuse(None);
    s.click("mod-purge-confirm");
    s.answered();
    assert_eq!(s.api.calls(), ["purge 5 20", "purge 5 20"]);
    assert!(!s.shows("mod-purge"));
}

/// Edge case: the window is closed before the answer comes.
#[gpui::test]
fn a_closed_window_still_tells_how_it_ended(cx: &mut TestAppContext) {
    let mut s = screen(cx);
    for refused in [None, Some(ModerationError::Unconfirmed)] {
        s.api.refuse(refused);
        s.purge();
        s.click("mod-purge-confirm");
        s.vcx.simulate_keystrokes("escape");
        assert!(!s.shows("mod-purge"));
        let before = s.toasts();
        s.answered();
        assert_eq!(s.toasts(), before + 1);
    }
}
