//! What happens on a server many times a second and shows nowhere draws no
//! frame of the window (D-585). One test: the frames are counted for the
//! whole process.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

mod common;

use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui::{App, AppContext as _, Entity, TestAppContext, VisualTestContext, px, size};
use owncord_app::process::metrics;
use owncord_app::window::shell::AppShell;
use owncord_client::types::{
    ChannelId, DeltaGroup, DeltaKind, MessageId, Rev, SessionId, ThreadInfo, ThreadRow, UnreadRow,
};
use owncord_ui::DestinationRegistry;
use owncord_viewmodel::{TimeZone, ViewModels, fixtures};

struct Screen {
    models: Entity<ViewModels>,
    vcx: VisualTestContext,
}

impl Screen {
    fn open(cx: &mut TestAppContext) -> Self {
        owncord_ui::testing::init(cx);
        let models = cx.update(|cx| {
            let m = cx.new(|cx| ViewModels::new(cx, TimeZone::UTC, Rc::new(|_| {})));
            fixtures::load(&m, here(), 40, cx);
            m
        });
        let mut registry = DestinationRegistry::new();
        let chat = Rc::new(common::Chat::default());
        cx.update(|cx| feat_chat::register(&mut registry, models.clone(), chat, None, cx));
        let (m, registry) = (models.clone(), Rc::new(registry));
        let (_, _, vcx) =
            owncord_ui::testing::open_window(cx, size(px(1280.), px(720.)), move |w, cx| {
                cx.new(|cx| AppShell::new(m, registry, w, cx))
            });
        vcx.run_until_parked();
        Self { models, vcx }
    }

    /// The frames that `change` draws.
    fn frames(&mut self, change: impl FnOnce(&Entity<ViewModels>, &mut App)) -> u64 {
        let before = metrics::frames();
        let models = self.models.clone();
        self.vcx.update(|_, cx| change(&models, cx));
        self.vcx.run_until_parked();
        metrics::frames() - before
    }

    /// The frames of the next `time`, in steps of 50 ms.
    fn pass(&mut self, time: Duration) -> u64 {
        let before = metrics::frames();
        let step = Duration::from_millis(50);
        for _ in 0..time.as_millis() / step.as_millis() {
            self.vcx.executor().advance_clock(step);
            self.vcx.run_until_parked();
        }
        metrics::frames() - before
    }
}

fn here() -> SessionId {
    SessionId::new(1).unwrap()
}

/// A server that is signed in to and not shown.
fn away() -> SessionId {
    SessionId::new(101).unwrap()
}

fn apply(models: &Entity<ViewModels>, session: SessionId, kind: DeltaKind, cx: &mut App) {
    let group = DeltaGroup::new(session, Rev(90), vec![kind]);
    models.update(cx, |m, cx| m.apply_group(group, cx));
}

fn unread(channel: i64, unread: u32, last: i64) -> DeltaKind {
    let mut row = UnreadRow::default();
    (row.unread, row.last_message) = (unread, MessageId::new(last));
    DeltaKind::UnreadChanged {
        channel: ChannelId::new(channel).unwrap(),
        unread: row,
    }
}

fn thread(replies: i64) -> DeltaKind {
    let info: ThreadInfo = serde_json::from_value(serde_json::json!({
        "id": 60, "parent_id": fixtures::GENERAL, "name": "map vote",
        "starter_message_id": 3, "archived": false, "locked": false,
        "auto_archive_minutes": 1440, "message_count": replies,
        "created_at": "2026-12-19T10:00:00Z"
    }))
    .unwrap();
    DeltaKind::ThreadsChanged {
        threads: Arc::from([Arc::new(ThreadRow::from_wire(&info, Some(true)))]),
    }
}

#[gpui::test]
fn what_shows_nowhere_draws_no_frame(cx: &mut TestAppContext) {
    let mut s = Screen::open(cx);
    s.frames(|m, cx| {
        let servers = m.read(cx).servers.clone();
        servers.update(cx, |s, cx| {
            s.signed_in("club:8443", "Book club", away());
            cx.notify();
        });
    });

    let typing = |users: &'static [i64]| {
        move |m: &Entity<ViewModels>, cx: &mut App| {
            fixtures::set_typing(m, away(), fixtures::GENERAL, users, cx);
        }
    };
    assert_eq!(s.frames(typing(&[2])), 0, "typing on another server");
    assert_eq!(s.frames(typing(&[])), 0, "and no more");
    assert_eq!(s.frames(|m, cx| apply(m, away(), thread(1), cx)), 0);
    assert!(s.frames(|m, cx| apply(m, away(), unread(2, 1, 5), cx)) > 0);
    let second = s.frames(|m, cx| apply(m, away(), unread(2, 2, 6), cx));
    assert_eq!(second, 0, "its tab has the dot already");

    assert!(s.frames(|m, cx| apply(m, here(), unread(2, 100, 5), cx)) > 0);
    let more = s.frames(|m, cx| apply(m, here(), unread(2, 100, 6), cx));
    assert_eq!(more, 0, "99+ stays 99+");
    let elsewhere = |m: &Entity<ViewModels>, cx: &mut App| {
        fixtures::set_typing(m, here(), 2, &[2], cx);
    };
    assert_eq!(s.frames(elsewhere), 0, "typing in another channel");

    let general = |m: &Entity<ViewModels>, cx: &mut App| {
        fixtures::set_typing(m, here(), fixtures::GENERAL, &[2], cx);
    };
    assert!(s.frames(general) > 0, "typing in the open one");
    assert!(s.vcx.debug_bounds("typing-dots").is_some());

    // The dots move in the frame that is there. The caret of the composer
    // blinks for its first 30 seconds.
    s.vcx.update(|window, _| window.activate_window());
    s.vcx.run_until_parked();
    assert!(s.vcx.update(|window, _| window.is_window_active()));
    s.pass(Duration::from_secs(32));
    assert_eq!(s.pass(Duration::from_secs(3)), 0, "the typing dots");
}
