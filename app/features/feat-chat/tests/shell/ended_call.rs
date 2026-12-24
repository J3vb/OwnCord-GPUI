//! The bottom bar while a server's session ended and the call is on another
//! one (UI-173).

use owncord_client::types::{ConnectionState, DeltaGroup, DeltaKind, Rev, TerminalReason};

use super::*;

/// The shell with the shown server signed out, and a call on `on`.
fn signed_out(
    cx: &mut TestAppContext,
    on: SessionId,
) -> (Rc<Sent>, VisualTestContext, Entity<ViewModels>) {
    let (_, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let club = SessionId::new(100).unwrap();
    let tree = DeltaKind::ChannelTreeChanged {
        channels: fixtures::channels(),
    };
    vcx.update(|_, cx| {
        let servers = models.read(cx).servers.clone();
        servers.update(cx, |s, cx| {
            s.signed_in("club:8443", "Book club", club);
            s.activate(session());
            cx.notify();
        });
        models.update(cx, |m, cx| {
            m.apply_group(DeltaGroup::new(club, Rev(1), vec![tree]), cx);
        });
        fixtures::call(&models, on, Duration::from_secs(761), cx);
        servers.update(cx, |s, cx| {
            let end = ConnectionState::Terminal(TerminalReason::AuthFailed);
            s.set_state(session(), &end);
            cx.notify();
        });
    });
    vcx.run_until_parked();
    (sent, vcx, models)
}

/// The own part of the bar and the call's place, time and Leave stay under
/// the page, until the call ends.
#[gpui::test]
fn a_call_on_another_server_keeps_the_bottom_bar(cx: &mut TestAppContext) {
    let club = SessionId::new(100).unwrap();
    let (sent, mut vcx, models) = signed_out(cx, club);
    let page = bounds(&mut vcx, "ended-page");
    let own = bounds(&mut vcx, "user-bar");
    let call = bounds(&mut vcx, "ended-call");
    assert!(page.bottom() <= own.top() && own.right() < call.left());
    assert_eq!(call.right(), page.right(), "up to the page's edge");
    assert!(
        vcx.debug_bounds("user-identity").is_none(),
        "no status menu"
    );

    let time = bounds(&mut vcx, "ended-call-timer");
    let leave = bounds(&mut vcx, "ended-call-leave");
    assert!(time.right() < leave.left() && leave.right() < call.right());
    click(&mut vcx, "user-mute");
    click(&mut vcx, "ended-call-leave");
    assert_eq!(
        sent.voice.borrow().as_slice(),
        [
            VoiceAsk::Control(VoiceControl::Mute(true)),
            VoiceAsk::Leave(club)
        ]
    );

    vcx.update(|_, cx| {
        models.update(cx, |m, cx| {
            let none = owncord_client::types::CallStatus::Idle;
            m.set_call_status(none, std::time::Instant::now(), cx);
        });
    });
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("ended-call").is_none());
    assert!(vcx.debug_bounds("user-bar").is_none());
    let alone = bounds(&mut vcx, "ended-page");
    assert_eq!(
        alone.bottom(),
        px(720.) - alone.left(),
        "the page as it was"
    );
}

/// A call on the server that ended is over with it.
#[gpui::test]
fn the_ended_servers_own_call_has_no_bar(cx: &mut TestAppContext) {
    let (_, mut vcx, _) = signed_out(cx, session());
    bounds(&mut vcx, "ended-page");
    assert!(vcx.debug_bounds("ended-call").is_none());
}
