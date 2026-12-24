//! Servers in the background that are offline or signed the user out
//! (UI-172).

use owncord_client::types::{ConnectionState, TerminalReason};
use owncord_testserver::pending_cert;

use super::server_folders::{drag, open_three};
use super::*;

const CLUB: u64 = 100;
const WORK: u64 = 101;

fn shown(vcx: &mut VisualTestContext, name: &'static str) -> bool {
    vcx.debug_bounds(name).is_some()
}

fn servers(
    models: &Entity<ViewModels>,
    vcx: &mut VisualTestContext,
    f: impl FnOnce(&mut owncord_viewmodel::ServerList),
) {
    vcx.update(|_, cx| {
        let servers = models.read(cx).servers.clone();
        servers.update(cx, |s, cx| {
            f(s);
            cx.notify();
        });
    });
    // The tabs fit the width of the frame before.
    for _ in 0..2 {
        vcx.update(|window, _| window.refresh());
        vcx.run_until_parked();
    }
}

fn lose(models: &Entity<ViewModels>, vcx: &mut VisualTestContext, session: u64) {
    let session = SessionId::new(session).unwrap();
    servers(models, vcx, |s| {
        s.wait_for(session);
        s.set_state(session, &ConnectionState::ServerBusy);
    });
}

fn sign_out(models: &Entity<ViewModels>, vcx: &mut VisualTestContext, session: u64) {
    let state = ConnectionState::Terminal(TerminalReason::AuthFailed);
    servers(models, vcx, |s| {
        s.set_state(SessionId::new(session).unwrap(), &state);
    });
}

fn add_servers(models: &Entity<ViewModels>, vcx: &mut VisualTestContext, count: u64) {
    servers(models, vcx, |s| {
        for n in 0..count {
            let session = SessionId::new(200 + n).unwrap();
            s.signed_in(&format!("s{n}"), &format!("Server number {n}"), session);
        }
        s.activate(session());
    });
}

/// The icon of the tab has a sign on its lower corner, also beside the dot of
/// unread messages, and hovering says why. The server on screen has none.
#[gpui::test]
fn the_tab_of_a_server_that_is_away_has_a_sign(cx: &mut TestAppContext) {
    let (_, mut vcx, models) = open_three(cx, 1280.);
    servers(&models, &mut vcx, |s| {
        s.set_unread(SessionId::new(CLUB).unwrap(), true, 0);
    });
    assert!(!shown(&mut vcx, "server-offline-club:8443"));
    hover(&mut vcx, "server-tab-1");
    vcx.executor().advance_clock(Duration::from_secs(2));
    vcx.run_until_parked();
    assert!(!shown(&mut vcx, "whole-name"), "nothing to say");

    lose(&models, &mut vcx, CLUB);
    sign_out(&models, &mut vcx, WORK);
    let sign = bounds(&mut vcx, "server-offline-club:8443");
    let dot = bounds(&mut vcx, "server-unread-club:8443");
    assert!(dot.bottom() < sign.center().y, "one corner each");
    let tab = bounds(&mut vcx, "server-tab-1");
    assert!(sign.bottom() < tab.bottom(), "all of it shows");
    assert!(shown(&mut vcx, "server-needs-you-work:8443"));
    hover(&mut vcx, "server-tab-2");
    vcx.executor().advance_clock(Duration::from_secs(2));
    vcx.run_until_parked();
    assert!(
        shown(&mut vcx, "whole-name"),
        "the name fits, the reason not"
    );

    // It signs the user in again, and then shows another certificate.
    let work = SessionId::new(WORK).unwrap();
    servers(&models, &mut vcx, |s| {
        s.set_state(work, &ConnectionState::ServerBusy);
    });
    assert!(!shown(&mut vcx, "server-needs-you-work:8443"));
    let asks = ConnectionState::Paused(pending_cert("work:8443", "BB", Some("AA")));
    servers(&models, &mut vcx, |s| {
        s.set_state(work, &asks);
    });
    assert!(shown(&mut vcx, "server-needs-you-work:8443"));

    servers(&models, &mut vcx, |s| {
        s.activate(SessionId::new(CLUB).unwrap());
    });
    assert!(!shown(&mut vcx, "server-offline-club:8443"), "on screen");
}

/// The icons of a folder and the rows of its list have the signs too. In the
/// narrow tab the two small icons have one together, and the key wins.
#[gpui::test]
fn a_folder_shows_who_is_away(cx: &mut TestAppContext) {
    let (_, mut vcx, models) = open_three(cx, 1280.);
    drag(&mut vcx, "server-tab-2", "server-tab-1", 0.5);
    let before = bounds(&mut vcx, "server-folder-1").size.width;
    lose(&models, &mut vcx, CLUB);
    let folder = bounds(&mut vcx, "server-folder-1");
    assert!(folder.contains(&bounds(&mut vcx, "server-offline-club:8443").center()));
    assert_eq!(folder.size.width, before + px(4.), "room for the sign");

    click(&mut vcx, "server-folder-1");
    let row = bounds(&mut vcx, "server-offline-club:8443");
    assert!(row.top() > folder.bottom(), "in the list");
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();

    add_servers(&models, &mut vcx, 12);
    let narrow = bounds(&mut vcx, "server-folder-1");
    assert!(narrow.size.width < folder.size.width, "icons only");
    assert!(shown(&mut vcx, "server-folder-1-away"));
    assert!(!shown(&mut vcx, "server-offline-club:8443"));
}

/// The tabs are fitted to the width the window has now, with nothing else
/// that draws them again.
#[gpui::test]
fn the_tabs_fit_a_window_of_another_size(cx: &mut TestAppContext) {
    let (_, mut vcx, models) = open_three(cx, 1600.);
    add_servers(&models, &mut vcx, 2);
    let wide = bounds(&mut vcx, "server-tab-1").size.width;
    vcx.simulate_resize(size(px(800.), px(720.)));
    vcx.run_until_parked();
    assert!(bounds(&mut vcx, "server-tab-1").size.width < wide);
    vcx.simulate_resize(size(px(1600.), px(720.)));
    vcx.run_until_parked();
    assert_eq!(bounds(&mut vcx, "server-tab-1").size.width, wide);
}

/// The button for the tabs that do not fit has a dot while a server behind it
/// has unread messages; mentions have their number instead.
#[gpui::test]
fn the_button_for_hidden_tabs_says_what_is_unread(cx: &mut TestAppContext) {
    let (_, mut vcx, models) = open_three(cx, 1280.);
    add_servers(&models, &mut vcx, 30);
    assert!(shown(&mut vcx, "server-tabs-more"));
    assert!(!shown(&mut vcx, "server-tabs-more-unread"));
    let last = SessionId::new(229).unwrap();
    servers(&models, &mut vcx, |s| {
        s.set_unread(last, true, 0);
    });
    assert!(shown(&mut vcx, "server-tabs-more-unread"));
    servers(&models, &mut vcx, |s| {
        s.set_unread(last, true, 2);
    });
    assert!(
        !shown(&mut vcx, "server-tabs-more-unread"),
        "the number says it"
    );
}
