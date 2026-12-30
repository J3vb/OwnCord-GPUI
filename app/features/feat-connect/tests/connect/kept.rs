//! A tab the launch opened with what was kept, before its server said a word
//! (D-563): what it says meanwhile, and a sign-in the server then refuses.

use std::time::Instant;

use gpui::{Context, IntoElement, ParentElement as _, Render, Styled as _, Window, div};
use owncord_client::types::{AttemptId, ConnectionState, TerminalReason};
use owncord_ui::toast::{Toasts, shown as messages};
use owncord_viewmodel::{ConnectionBadge, Lost, ServerEntry, SessionEnd};

use super::*;

/// The answer of a launch whose server at `key` said nothing in time.
pub(super) fn waiting_for(key: &str, id: u64) -> Option<Result<BackendStep, StepFailure>> {
    let Some(Ok(BackendStep::Connected(mut info))) = signed_in_to(key, id) else {
        panic!();
    };
    info.waiting = true;
    Some(Ok(BackendStep::Connected(info)))
}

fn s(id: u64) -> SessionId {
    SessionId::new(id).unwrap()
}

const REFUSED: ConnectionState = ConnectionState::Terminal(TerminalReason::AuthFailed);

fn dialling() -> ConnectionState {
    let attempt = AttemptId(1);
    ConnectionState::Connecting { attempt }
}

/// The sign-in screen with the messages over it.
struct Page(Entity<ConnectView>);

impl Render for Page {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let screen = self.0.clone();
        div().size_full().child(screen).children(Toasts::global(cx))
    }
}

struct Rig {
    fake: Rc<Fake>,
    models: Entity<ViewModels>,
    vcx: VisualTestContext,
}

impl Rig {
    fn new(cx: &mut TestAppContext, fake: Rc<Fake>) -> Self {
        let (models, backend) = launch(cx, Rc::clone(&fake));
        let m = models.clone();
        let (_, _, vcx) =
            owncord_ui::testing::open_window(cx, size(px(1280.), px(720.)), move |w, cx| {
                let screen = cx.new(|cx| ConnectView::new(backend, m, w, cx));
                cx.new(|_| Page(screen))
            });
        vcx.run_until_parked();
        Self { fake, models, vcx }
    }

    /// The connection of session `id` changes, as the app hears of it.
    fn state(&mut self, id: u64, state: &ConnectionState) {
        let models = self.models.clone();
        self.vcx.update(|_, cx| {
            let servers = models.read(cx).servers.clone();
            servers.update(cx, |l, cx| {
                if l.set_state(s(id), state) {
                    cx.notify();
                }
            });
        });
        self.vcx.run_until_parked();
    }

    /// Session `id` is gone.
    fn over(&mut self, id: u64) {
        let models = self.models.clone();
        self.vcx.update(|_, cx| {
            let over = DeltaGroup::new(s(id), Rev(1), vec![DeltaKind::SessionEnded]);
            models.update(cx, |m, cx| m.apply_group(over, cx));
        });
        self.state(id, &ConnectionState::Closed);
    }

    fn entry(&mut self, id: u64) -> ServerEntry {
        let entry = |m: &ViewModels, cx: &App| m.servers.read(cx).entry(s(id)).cloned();
        self.vcx.read_entity(&self.models, entry).unwrap()
    }

    fn main(&mut self) -> Route {
        let main = |m: &ViewModels, cx: &App| m.navigator.read(cx).main();
        self.vcx.read_entity(&self.models, main)
    }

    fn renewals(&self) -> Vec<String> {
        let calls = self.fake.calls.borrow();
        let renewals = calls.iter().filter(|c| c.starts_with("renew"));
        renewals.cloned().collect()
    }
}

/// Two servers, one of them slow: the other is not held up, and the slow one
/// is only said to give no answer after three seconds.
#[gpui::test]
fn a_slow_server_connects_quietly_beside_another(cx: &mut TestAppContext) {
    let replies = [
        ("home", 0, waiting_for("home", 1)),
        ("work", 0, signed_in_to("work", 2)),
    ];
    let mut rig = Rig::new(cx, launching(&["home", "work"], replies));
    for id in [1, 2] {
        rig.state(id, &dialling());
        let e = rig.entry(id);
        assert_eq!((e.badge, e.lost), (ConnectionBadge::Connecting, None));
    }
    rig.state(
        2,
        &ConnectionState::Connected {
            attempt: AttemptId(1),
            restart_at: None,
        },
    );
    assert_eq!(rig.main(), Route::Server { session: s(1) });
    wait(&mut rig.vcx, 2);
    assert_eq!(rig.entry(1).lost, None);
    wait(&mut rig.vcx, 1);
    assert_eq!(rig.entry(1).lost, Some(Lost::Dialling));
    assert_eq!(rig.entry(2).lost, None);
    rig.state(
        1,
        &ConnectionState::Connected {
            attempt: AttemptId(1),
            restart_at: None,
        },
    );
    assert_eq!(rig.entry(1).lost, None);
    assert!(rig.renewals().is_empty());
}

/// Edge case: a start without a network. The tab stays with what was kept,
/// says so at once, and nothing signs in anew.
#[gpui::test]
fn an_offline_start_keeps_the_tab_and_says_so(cx: &mut TestAppContext) {
    let mut rig = Rig::new(
        cx,
        launching(&["home"], [("home", 0, waiting_for("home", 1))]),
    );
    rig.state(1, &dialling());
    let away = ConnectionState::Reconnecting {
        failures: 1,
        retry_at: Instant::now() + Duration::from_secs(5),
        why: Some(Unreached::Offline),
        can_retry_now: true,
    };
    rig.state(1, &away);
    let e = rig.entry(1);
    assert!(matches!(e.lost, Some(Lost::Waiting { .. })));
    assert_eq!((e.missed, e.ended), (Some(Unreached::Offline), None));
    wait(&mut rig.vcx, 600);
    assert_eq!(tabs(&rig.models, &mut rig.vcx), ["home"]);
    assert_eq!(rig.main(), Route::Server { session: s(1) });
    assert!(rig.renewals().is_empty());
    assert!(rig.vcx.update(|_, cx| messages(cx)).is_empty());
}

/// The server refuses the kept sign-in: the saved password signs in, and the
/// new session comes in the same tab and channel, without a word.
#[gpui::test]
fn a_refused_sign_in_is_replaced_in_its_tab(cx: &mut TestAppContext) {
    let fake = launching(&["home"], [("home", 0, waiting_for("home", 1))]);
    let anew = (Duration::from_secs(1), signed_in_to("home", 2));
    fake.renewals.borrow_mut().insert(1, anew);
    let mut rig = Rig::new(cx, fake);
    let channel = ChannelId::new(5).unwrap();
    let models = rig.models.clone();
    rig.vcx.update(|_, cx| {
        let navigator = models.read(cx).navigator.clone();
        navigator.update(cx, |n, _| n.open_channel(s(1), channel));
    });
    rig.state(1, &dialling());
    rig.state(1, &REFUSED);
    assert_eq!(rig.renewals(), ["renew 1"]);
    // The refused session ends before the next one starts.
    for over in [false, true] {
        if over {
            rig.over(1);
        }
        let e = rig.entry(1);
        assert_eq!((e.badge, e.ended), (ConnectionBadge::Connecting, None));
        let session = s(1);
        assert_eq!(rig.main(), Route::Channel { session, channel });
    }
    wait(&mut rig.vcx, 1);
    assert_eq!(tabs(&rig.models, &mut rig.vcx), ["home"]);
    let session = s(2);
    assert_eq!(rig.main(), Route::Channel { session, channel });
    assert_eq!(rig.entry(2).ended, None);
    assert!(rig.vcx.update(|_, cx| messages(cx)).is_empty());

    // Once: the next refusal asks.
    rig.state(2, &REFUSED);
    assert_eq!(rig.entry(2).ended, Some(SessionEnd::SignedOut));
    assert_eq!(rig.renewals(), ["renew 1"]);
}

/// Edge case: the sign-in with the saved password takes long. The tab says so
/// three seconds after it opened, and no more once the new session is there.
#[gpui::test]
fn a_slow_replacement_is_said_after_three_seconds(cx: &mut TestAppContext) {
    let fake = launching(&["home"], [("home", 0, waiting_for("home", 1))]);
    let anew = (Duration::from_secs(10), signed_in_to("home", 2));
    fake.renewals.borrow_mut().insert(1, anew);
    let mut rig = Rig::new(cx, fake);
    rig.state(1, &dialling());
    wait(&mut rig.vcx, 1);
    rig.state(1, &REFUSED);
    rig.over(1);
    assert_eq!(rig.entry(1).lost, None);
    wait(&mut rig.vcx, 2);
    let e = rig.entry(1);
    assert_eq!((e.lost, e.ended), (Some(Lost::Dialling), None));
    wait(&mut rig.vcx, 8);
    assert_eq!(rig.entry(2).lost, None);
}

/// Edge case: the user closes the tab just when the new session is there. It
/// ended with the tab, which stays closed.
#[gpui::test]
fn a_tab_closed_just_then_does_not_come_back(cx: &mut TestAppContext) {
    let replies = [
        ("home", 0, waiting_for("home", 1)),
        ("work", 0, signed_in_to("work", 2)),
    ];
    let fake = launching(&["home", "work"], replies);
    let anew = (Duration::from_secs(1), signed_in_to("home", 3));
    fake.renewals.borrow_mut().insert(1, anew);
    let mut rig = Rig::new(cx, fake);
    rig.state(1, &REFUSED);
    let models = rig.models.clone();
    rig.vcx
        .update(|_, cx| models.update(cx, |m, cx| m.leave_server(s(1), cx)));
    wait(&mut rig.vcx, 1);
    assert_eq!(rig.renewals(), ["renew 1"]);
    assert_eq!(tabs(&rig.models, &mut rig.vcx), ["work"]);
    assert_eq!(rig.main(), Route::Server { session: s(2) });
    assert!(rig.vcx.update(|_, cx| messages(cx)).is_empty());
}

/// A wrong saved password asks: with its page in the tab that shows, with a
/// message that leads there for one behind another server.
#[gpui::test]
fn a_wrong_saved_password_asks(cx: &mut TestAppContext) {
    let replies = [
        ("home", 0, waiting_for("home", 1)),
        ("work", 0, waiting_for("work", 2)),
    ];
    let fake = launching(&["home", "work"], replies);
    for id in [1, 2] {
        let gone = Some(Err(FailureKind::SavedPasswordGone.into()));
        fake.renewals
            .borrow_mut()
            .insert(id, (Duration::ZERO, gone));
    }
    let mut rig = Rig::new(cx, fake);
    rig.state(1, &REFUSED);
    assert_eq!(rig.entry(1).ended, Some(SessionEnd::SignedOut));
    assert_eq!(rig.main(), Route::Server { session: s(1) });
    assert!(rig.vcx.update(|_, cx| messages(cx)).is_empty());

    rig.state(2, &REFUSED);
    assert_eq!(rig.renewals(), ["renew 1", "renew 2"]);
    let said = rig.vcx.update(|_, cx| messages(cx));
    assert_eq!(said.len(), 1);
    assert_eq!(said[0].message, "work needs you to sign in again.");
    click(&mut rig.vcx, "toast-action");
    assert_eq!(rig.main(), Route::Server { session: s(2) });
    assert_eq!(rig.entry(2).ended, Some(SessionEnd::SignedOut));
}

/// Edge case: the message is still there when the user has closed that tab.
/// It leads to the sign-in screen, for the same server.
#[gpui::test]
fn the_message_of_a_closed_tab_leads_to_the_sign_in_screen(cx: &mut TestAppContext) {
    let replies = [
        ("home", 0, signed_in_to("home", 1)),
        ("work", 0, waiting_for("work", 2)),
    ];
    let fake = launching(&["home", "work"], replies);
    let gone = Some(Err(FailureKind::SavedPasswordGone.into()));
    (fake.renewals.borrow_mut()).insert(2, (Duration::ZERO, gone));
    let mut rig = Rig::new(cx, fake);
    rig.state(2, &REFUSED);
    let models = rig.models.clone();
    rig.vcx
        .update(|_, cx| models.update(cx, |m, cx| m.leave_server(s(2), cx)));
    click(&mut rig.vcx, "toast-action");
    assert_eq!(rig.main(), Route::Connect);
    let calls = rig.fake.calls.borrow();
    assert_eq!(calls.last().unwrap(), "come_back work 7");
}

/// Edge case: the refused session is gone and no other one started. Its tab
/// has nothing to show, so it goes and the message asks.
#[gpui::test]
fn a_replacement_that_stopped_halfway_leaves_no_dead_tab(cx: &mut TestAppContext) {
    let replies = [
        ("home", 0, waiting_for("home", 1)),
        ("work", 0, signed_in_to("work", 2)),
    ];
    let fake = launching(&["home", "work"], replies);
    let failed = Ok(BackendStep::NotConnected(FailureKind::Server));
    let halfway = (Duration::from_secs(1), Some(failed));
    fake.renewals.borrow_mut().insert(1, halfway);
    let mut rig = Rig::new(cx, fake);
    rig.state(1, &REFUSED);
    rig.over(1);
    wait(&mut rig.vcx, 1);
    assert_eq!(tabs(&rig.models, &mut rig.vcx), ["work"]);
    assert_eq!(rig.main(), Route::Server { session: s(2) });
    let said = rig.vcx.update(|_, cx| messages(cx));
    assert_eq!(said[0].message, "home needs you to sign in again.");
}
