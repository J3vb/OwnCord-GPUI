//! Links and clicks on the app's notices on the UI thread (design note
//! `docs/architecture/platform.md` section 3): a deep link or a
//! notification click opens a channel only when the named server is signed
//! in and the channel is in its tree (DL-2).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

#[path = "common/recorder.rs"]
mod recorder;

use std::rc::Rc;
use std::sync::Arc;

use gpui::{Entity, TestAppContext};
use owncord_app::alerts;
use owncord_app::desktop::apply;
use owncord_app::desktop::links::{given_by_the_system, set_jump, watch_pending_links};
use owncord_app::window::main::opened;
use owncord_client::platform::{
    DeepLink, LinkHost, NoticeTarget, PlatformEvent, deep_link, platform_events,
};
use owncord_client::types::{ChannelId, MessageId, SessionId};
use owncord_viewmodel::{OnConnect, Route, ViewModels, fixtures};
use recorder::Recorder;

fn loaded(cx: &mut TestAppContext) -> (Entity<ViewModels>, SessionId) {
    let session = SessionId::new(1).unwrap();
    let models = cx.update(|cx| {
        let m = fixtures::models(cx);
        fixtures::load(&m, session, 5, cx);
        m
    });
    cx.run_until_parked();
    (models, session)
}

fn main_channel(models: &Entity<ViewModels>, cx: &mut TestAppContext) -> Option<ChannelId> {
    cx.update(|cx| models.read(cx).navigator.read(cx).main_channel())
}

fn link(s: &str) -> PlatformEvent {
    PlatformEvent::OpenLink(deep_link::parse(s).unwrap())
}

fn general() -> ChannelId {
    ChannelId::new(fixtures::GENERAL).unwrap()
}

#[gpui::test]
fn a_link_to_a_channel_of_the_signed_in_server_opens_it(cx: &mut TestAppContext) {
    let (models, _) = loaded(cx);
    assert_eq!(main_channel(&models, cx), None);
    cx.update(|cx| {
        apply(
            link("owncord-next://message/1/3?host=chat.example%3A8443"),
            &models,
            cx,
        )
    });
    assert_eq!(main_channel(&models, cx), Some(general()));
}

/// An iPhone hands a link to the running app; one that cannot be read only
/// brings the app up.
#[gpui::test]
async fn a_link_the_system_hands_over_opens_its_channel(cx: &mut TestAppContext) {
    let (models, _) = loaded(cx);
    let (tx, mut events) = platform_events();
    let mut given = given_by_the_system(tx);
    given(vec![
        "owncord-next://channel/1".into(),
        "owncord-next://channel/general".into(),
    ]);
    let first = events.next().await.unwrap();
    cx.update(|cx| apply(first, &models, cx));
    assert_eq!(main_channel(&models, cx), Some(general()));
    assert_eq!(events.next().await, Some(PlatformEvent::Activate));
}

#[gpui::test]
fn a_link_without_a_host_targets_the_active_server(cx: &mut TestAppContext) {
    let (models, _) = loaded(cx);
    cx.update(|cx| apply(link("owncord-next://channel/1"), &models, cx));
    assert_eq!(main_channel(&models, cx), Some(general()));
}

#[gpui::test]
fn a_link_to_another_server_or_an_unknown_channel_does_not_navigate(cx: &mut TestAppContext) {
    let (models, _) = loaded(cx);
    cx.update(|cx| {
        apply(
            link("owncord-next://channel/1?host=other.example"),
            &models,
            cx,
        );
        apply(link("owncord-next://channel/999999"), &models, cx);
        apply(
            PlatformEvent::OpenLink(DeepLink::Channel {
                channel: general(),
                host: Some(LinkHost::new("user@chat.example:8443").unwrap()),
            }),
            &models,
            cx,
        );
        apply(link("owncord-next://invite/abc"), &models, cx);
    });
    assert_eq!(main_channel(&models, cx), None);
}

#[gpui::test]
fn a_notification_click_for_an_ended_sign_in_is_dropped(cx: &mut TestAppContext) {
    let (models, session) = loaded(cx);
    let click = |session| {
        PlatformEvent::NotificationActivated(NoticeTarget {
            session,
            server: "chat.example:8443".into(),
            channel: general(),
            message: MessageId::new(3),
        })
    };
    cx.update(|cx| apply(click(SessionId::new(2).unwrap()), &models, cx));
    assert_eq!(main_channel(&models, cx), None);
    cx.update(|cx| apply(click(session), &models, cx));
    assert_eq!(main_channel(&models, cx), Some(general()));
}

/// An invite to a server that is signed in to shows that server; any other
/// one goes to the sign-in screen, and nobody is signed out.
#[gpui::test]
fn an_invite_link_goes_to_the_sign_in_screen_unless_already_in(cx: &mut TestAppContext) {
    let (models, session) = loaded(cx);
    let navigator = cx.update(|cx| models.read(cx).navigator.clone());
    cx.update(|cx| {
        apply(
            link(&format!(
                "owncord-next://invite/abc?host=new.example&fp={}",
                "0a".repeat(32)
            )),
            &models,
            cx,
        );
    });
    cx.update(|cx| {
        assert_eq!(navigator.read(cx).main(), Route::Connect);
        assert_eq!(models.read(cx).servers.read(cx).entries().len(), 1);
        let wish = navigator.update(cx, |n, _| n.take_on_connect());
        let Some(OnConnect::Invite(invite)) = wish else {
            panic!("{wish:?}");
        };
        assert_eq!(invite.code.as_str(), "abc");
        assert_eq!(invite.host.unwrap().as_str(), "new.example");
        assert!(invite.cert.is_some());
        apply(
            link("owncord-next://invite/abc?host=chat.example:8443"),
            &models,
            cx,
        );
    });
    cx.update(|cx| {
        assert_eq!(navigator.read(cx).session(), Some(session));
        let wish = navigator.update(cx, |n, _| n.take_on_connect());
        assert_eq!(wish, None);
    });
}

/// The link that started the app arrives before any sign-in: it waits and
/// opens once that server's channels load; a newer link replaces it.
#[gpui::test]
fn a_link_that_starts_the_app_opens_once_the_channels_load(cx: &mut TestAppContext) {
    let session = SessionId::new(1).unwrap();
    let models = cx.update(fixtures::models);
    let _watch = cx.update(|cx| watch_pending_links(&models, cx));
    cx.update(|cx| {
        apply(link("owncord-next://channel/999999"), &models, cx);
        apply(
            link("owncord-next://channel/1?host=chat.example%3A8443"),
            &models,
            cx,
        );
    });
    assert_eq!(main_channel(&models, cx), None);
    cx.update(|cx| fixtures::load(&models, session, 5, cx));
    cx.run_until_parked();
    assert_eq!(main_channel(&models, cx), Some(general()));
}

fn click(session: SessionId, channel: i64, message: Option<i64>) -> PlatformEvent {
    PlatformEvent::NotificationActivated(NoticeTarget {
        session,
        server: "chat.example:8443".into(),
        channel: ChannelId::new(channel).unwrap(),
        message: message.and_then(MessageId::new),
    })
}

type Jumps = Rc<std::cell::RefCell<Vec<(SessionId, ChannelId, MessageId)>>>;

fn record_jumps(cx: &mut TestAppContext) -> Jumps {
    let jumps = Jumps::default();
    let out = Rc::clone(&jumps);
    cx.update(|cx| {
        let jump = move |s, c, m, _: &mut gpui::App| out.borrow_mut().push((s, c, m));
        set_jump(Rc::new(jump), cx);
    });
    jumps
}

/// A click on a notice shows its server, conversation and message, unlike a
/// link: another server is switched to, and a direct message opens.
#[gpui::test]
fn a_notification_click_opens_its_server_and_message(cx: &mut TestAppContext) {
    const DM: i64 = 60;
    let (models, first) = loaded(cx);
    let other = SessionId::new(2).unwrap();
    cx.update(|cx| {
        models.update(cx, |m, cx| {
            m.servers.update(cx, |s, _| {
                s.signed_in("other.example", "Other", other);
            });
        });
        fixtures::set_dms(&models, other, vec![fixtures::dm(DM, "fox", 2, "")], cx);
        fixtures::set_dms(&models, first, vec![fixtures::dm(DM, "fox", 2, "")], cx);
    });
    cx.run_until_parked();
    let jumps = record_jumps(cx);
    let navigator = cx.update(|cx| models.read(cx).navigator.clone());

    cx.update(|cx| apply(click(first, fixtures::GENERAL, Some(3)), &models, cx));
    assert_eq!(main_channel(&models, cx), Some(general()));
    cx.update(|cx| apply(click(other, DM, Some(7)), &models, cx));
    cx.run_until_parked();
    navigator.read_with(cx, |n, _| assert_eq!(n.session(), Some(other)));
    assert_eq!(main_channel(&models, cx), ChannelId::new(DM));
    cx.update(|cx| apply(click(first, fixtures::GENERAL, None), &models, cx));
    cx.run_until_parked();
    navigator.read_with(cx, |n, _| assert_eq!(n.session(), Some(first)));
    let at = |s, c: i64, m: i64| (s, ChannelId::new(c).unwrap(), MessageId::new(m).unwrap());
    assert_eq!(
        *jumps.borrow(),
        [at(first, fixtures::GENERAL, 3), at(other, DM, 7)]
    );
}

/// The channel already open still jumps to the message, and Settings over it
/// is asked to close.
#[gpui::test]
fn a_notification_click_for_the_open_channel_uncovers_it(cx: &mut TestAppContext) {
    let (models, session) = loaded(cx);
    let jumps = record_jumps(cx);
    let navigator = cx.update(|cx| models.read(cx).navigator.clone());
    cx.update(|cx| {
        apply(click(session, fixtures::GENERAL, None), &models, cx);
        navigator.update(cx, |n, _| {
            n.open_settings(owncord_viewmodel::SettingsTab::Account);
        });
    });
    let window = cx.add_window(|_, _| gpui::Empty);
    cx.update(|cx| {
        opened(Some(window.into()), cx);
        apply(click(session, fixtures::GENERAL, Some(4)), &models, cx);
    });
    assert!(navigator.update(cx, |n, _| n.take_close_request()));
    assert_eq!(jumps.borrow().len(), 1);
    // A chat turned off beside a call comes back.
    navigator.update(cx, |n, _| n.set_chat_hidden(true));
    cx.update(|cx| apply(click(session, fixtures::GENERAL, None), &models, cx));
    let shown = navigator.update(cx, |n, _| n.visible_panes().main_channel);
    assert_eq!(shown, Some(general()));
    // An id the session does not show is not opened.
    cx.update(|cx| apply(click(session, 999, Some(1)), &models, cx));
    assert_eq!(jumps.borrow().len(), 1);
}

/// Another server's notice leaves this server's settings, and what they
/// hold, alone until they closed.
#[gpui::test]
fn a_click_for_another_server_waits_for_settings_to_close(cx: &mut TestAppContext) {
    let (models, first) = loaded(cx);
    let other = SessionId::new(2).unwrap();
    cx.update(|cx| {
        models.update(cx, |m, cx| {
            m.servers.update(cx, |s, _| {
                s.signed_in("other.example", "Other", other);
            });
        });
        fixtures::set_dms(&models, other, vec![fixtures::dm(60, "fox", 2, "")], cx);
    });
    let navigator = cx.update(|cx| models.read(cx).navigator.clone());
    navigator.update(cx, |n, _| {
        n.open_channel(first, general());
        n.open_settings(owncord_viewmodel::SettingsTab::Account);
    });
    let window = cx.add_window(|_, _| gpui::Empty);
    cx.update(|cx| {
        opened(Some(window.into()), cx);
        apply(click(other, 60, None), &models, cx);
    });
    cx.run_until_parked();
    navigator.read_with(cx, |n, _| assert_eq!(n.session(), Some(first)));
    assert!(navigator.update(cx, |n, _| n.take_close_request()));
    navigator.update(cx, |n, cx| {
        n.close_settings();
        cx.notify();
    });
    cx.run_until_parked();
    navigator.read_with(cx, |n, _| assert_eq!(n.session(), Some(other)));
}

/// A link is followed like a notice: the settings close first, asking as
/// usual. Edge case: they stay open on the sign-in screen, where nothing may
/// open behind them, and a link that leads nowhere leaves them alone.
#[gpui::test]
fn a_link_waits_for_the_settings_to_close(cx: &mut TestAppContext) {
    let (models, session) = loaded(cx);
    let navigator = cx.update(|cx| models.read(cx).navigator.clone());
    let window = cx.add_window(|_, _| gpui::Empty);
    cx.update(|cx| opened(Some(window.into()), cx));
    let settings = |cx: &mut TestAppContext| {
        navigator.update(cx, |n, _| {
            n.open_settings(owncord_viewmodel::SettingsTab::Account);
        });
    };
    let asked = |cx: &mut TestAppContext| navigator.update(cx, |n, _| n.take_close_request());
    let follow = |cx: &mut TestAppContext, to: &str| {
        let event = link(&format!("owncord-next://{to}"));
        cx.update(|cx| apply(event, &models, cx));
        cx.run_until_parked();
    };
    settings(cx);
    follow(cx, "channel/999");
    assert!(!asked(cx));
    follow(cx, "channel/1");
    assert!(asked(cx));
    navigator.read_with(cx, |n, _| assert_eq!(n.session(), Some(session)));

    navigator.update(cx, |n, _| {
        n.show_connect();
    });
    settings(cx);
    follow(cx, "invite/abc?host=new.example");
    assert!(asked(cx));
    let wanted = |cx: &mut TestAppContext| navigator.read_with(cx, |n, _| n.is_wanted_on_connect());
    assert!(!wanted(cx), "the settings are still there");
    navigator.update(cx, |n, cx| {
        n.close_settings();
        cx.notify();
    });
    cx.run_until_parked();
    assert!(wanted(cx));
}

/// A Windows toast launches its link: the token of a live notice makes it a
/// click on that notice, any other link stays a link.
#[gpui::test]
fn a_toast_link_with_a_live_token_counts_as_the_click(cx: &mut TestAppContext) {
    let (models, session) = loaded(cx);
    let jumps = record_jumps(cx);
    let toast = |token: &str| PlatformEvent::NoticeLink {
        token: token.into(),
        link: deep_link::parse("owncord-next://message/1/3?host=other.example").unwrap(),
    };
    let live = NoticeTarget {
        session,
        server: "chat.example:8443".into(),
        channel: general(),
        message: MessageId::new(3),
    };
    let notifier = Recorder {
        live: Some(("live".into(), live)),
        ..Recorder::default()
    };
    cx.update(|cx| alerts::install(Arc::new(notifier), cx));
    cx.update(|cx| apply(toast("stale"), &models, cx));
    assert_eq!(main_channel(&models, cx), None, "a link to another server");
    cx.update(|cx| apply(toast("live"), &models, cx));
    assert_eq!(main_channel(&models, cx), Some(general()));
    assert_eq!(jumps.borrow().len(), 1);
}
