//! The servers whose certificate is trusted, on the Privacy & safety page
//! (UI-191).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

mod common;

use std::cell::RefCell;
use std::rc::Rc;

use common::{click, open, open_tab, press};
use gpui::{AppContext as _, TestAppContext, VisualTestContext};
use owncord_services::{TrustedServer, TrustedServers};
use owncord_viewmodel::SettingsTab;

/// Trusted servers with [`owncord_services::trusted_servers`].
struct Certificates(RefCell<Vec<TrustedServer>>);

impl TrustedServers for Certificates {
    fn list(&self) -> Vec<TrustedServer> {
        self.0.borrow().clone()
    }

    fn forget(&self, key: &str) {
        self.0.borrow_mut().retain(|s| *s.key != *key);
    }
}

/// A certificate is forgotten only after a yes, and the focus goes on to the
/// next server. Signed out, where one is accepted first, the page is there
/// for as long as something is trusted.
#[gpui::test]
fn a_trusted_certificate_is_forgotten_after_a_yes(cx: &mut TestAppContext) {
    let (view, _, mut vcx, models) = open(cx);
    let server = |key: &str, saved: Option<&str>| TrustedServer {
        key: key.into(),
        saved: saved.map(|name| (name.to_owned(), key.to_owned())),
        fingerprint: vec!["ab"; 32].join(":"),
    };
    let all = Rc::new(Certificates(RefCell::new(vec![
        server("chat.example", Some("Friends")),
        server("old.example", None),
    ])));
    vcx.update(|_, cx| owncord_services::init_trusted_servers(all.clone(), cx));
    open_tab(&mut vcx, &models, SettingsTab::PrivacySafety);
    for streaming in [true, false] {
        vcx.update(|_, cx| owncord_ui::streamer::set(streaming, cx));
        vcx.run_until_parked();
        for cover in ["server-name-cover", "streamer-cover"] {
            assert_eq!(vcx.debug_bounds(cover).is_some(), streaming, "{cover}");
        }
    }
    click(&mut vcx, "trusted-server-chat.example");
    press(&mut vcx, "escape");
    assert_eq!(all.list().len(), 2, "not without a yes");

    vcx.update(|_, cx| {
        models.read(cx).servers.clone().update(cx, |s, cx| {
            s.session_ended(common::session());
            cx.notify();
        });
    });
    let shown = |vcx: &mut VisualTestContext| vcx.read_entity(&view, |v, cx| v.shown_tab(cx));
    vcx.run_until_parked();
    assert_eq!(shown(&mut vcx), Some(SettingsTab::PrivacySafety));
    let focused =
        |vcx: &mut VisualTestContext| vcx.update(|w, cx| view.read(cx).focused_server(w, cx));
    for _ in 0..80 {
        if focused(&mut vcx).is_some() {
            break;
        }
        press(&mut vcx, "tab");
    }
    assert_eq!(focused(&mut vcx).as_deref(), Some("chat.example"));
    press(&mut vcx, "enter");
    click(&mut vcx, "trusted-server-forget-confirm");
    assert_eq!(all.list(), [server("old.example", None)]);
    assert_eq!(focused(&mut vcx).as_deref(), Some("old.example"));
    click(&mut vcx, "trusted-server-old.example");
    click(&mut vcx, "trusted-server-forget-confirm");
    assert_eq!(shown(&mut vcx), Some(SettingsTab::Appearance));
}
