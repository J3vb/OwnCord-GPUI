//! Platform events on the UI thread (design note
//! `docs/architecture-notes/platform.md` section 3): a deep link or a
//! notification click opens a channel only when the named server is signed
//! in and the channel is in its tree (DL-2).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

use std::rc::Rc;

use gpui::{AppContext as _, Entity, TestAppContext};
use owncord_app::platform::{apply, watch_pending_links};
use owncord_client::platform::{DeepLink, LinkHost, NoticeTarget, PlatformEvent, deep_link};
use owncord_client::types::{ChannelId, MessageId, SessionId};
use owncord_viewmodel::{TimeZone, ViewModels, fixtures};

fn loaded(cx: &mut TestAppContext) -> (Entity<ViewModels>, SessionId) {
    let session = SessionId::new(1).unwrap();
    let models = cx.update(|cx| {
        let m = cx.new(|cx| ViewModels::new(cx, TimeZone::UTC, Rc::new(|_| {})));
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

/// The link that started the app arrives before any sign-in: it waits and
/// opens once that server's channels load; a newer link replaces it.
#[gpui::test]
fn a_link_that_starts_the_app_opens_once_the_channels_load(cx: &mut TestAppContext) {
    let session = SessionId::new(1).unwrap();
    let models = cx.update(|cx| cx.new(|cx| ViewModels::new(cx, TimeZone::UTC, Rc::new(|_| {}))));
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
