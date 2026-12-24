//! Where a thread opens, what of it is read, and the way back to its newest
//! reply: the same as in a channel (UI-51).

use gpui::{ScrollDelta, ScrollEvent, point};
use owncord_client::types::{DeltaKind, Rev, UnreadRow};

use super::stickers::set;
use super::*;

const THREAD: i64 = 50;

struct Rig {
    shell: Entity<ServerShell>,
    sent: Rc<Sent>,
    vcx: VisualTestContext,
    models: Entity<ViewModels>,
}

/// General with a thread of 80 replies open beside it. `unread` is how many
/// of them the viewer, who follows the thread, has not read; `None` when the
/// viewer does not follow it.
fn open_thread(cx: &mut TestAppContext, unread: Option<u32>) -> Rig {
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    thread_delta(&models, &mut vcx, 2, vec![map_vote(unread.is_some())]);
    if let Some(unread) = unread {
        let mut row = UnreadRow::default();
        row.unread = unread;
        row.last_read = MessageId::new(80 - i64::from(unread));
        let counters = DeltaKind::UnreadChanged {
            channel: ch(THREAD),
            unread: row,
        };
        apply(&models, &mut vcx, 3, counters);
    }
    click(&mut vcx, "thread-chip-3");
    let mut r = Rig {
        shell,
        sent,
        vcx,
        models,
    };
    assert!(!r.reading(), "nothing is read before the replies are here");
    let snapshot = DeltaKind::WindowSnapshot {
        window: WindowKey(ch(THREAD)),
        rev: Rev(4),
        rows: fixtures::messages(THREAD, 80),
        stale: false,
    };
    apply(&r.models, &mut r.vcx, 4, snapshot);
    r
}

impl Rig {
    fn reading(&mut self) -> bool {
        let navigator = self
            .vcx
            .read_entity(&self.models, |m, _| m.navigator.clone());
        (self.vcx).read_entity(&navigator, |n, _| n.visible_panes().thread_at_bottom)
    }

    /// The unread bar's text and the message under the NEW line.
    fn marks(&mut self) -> (Option<String>, Option<MessageId>) {
        self.vcx.read_entity(&self.shell, |s, cx| {
            let panel = s.thread_panel().read(cx);
            let bar = panel.unread_bar_text(cx).map(|t| t.to_string());
            (bar, panel.new_line(cx))
        })
    }

    fn scroll_up(&mut self) {
        let position = bounds(&mut self.vcx, "thread-panel").center();
        self.vcx.simulate_event(ScrollEvent {
            position,
            delta: ScrollDelta::Pixels(point(px(0.), px(900.))),
            ..Default::default()
        });
        self.vcx.run_until_parked();
        assert!(!self.reading());
    }
}

/// A followed thread opens at the first unread reply, under the bar, and is
/// not read by opening; Mark as read goes to the newest reply.
#[gpui::test]
fn a_followed_thread_opens_at_the_new_line(cx: &mut TestAppContext) {
    let mut r = open_thread(cx, Some(40));
    let (bar, line) = r.marks();
    assert_eq!(line, MessageId::new(41));
    let bar = bar.expect("shown");
    assert!(bar.starts_with("40 new messages since "), "{bar}");
    assert!(!r.reading());
    let panel = bounds(&mut r.vcx, "thread-panel");
    for name in ["unread-bar", "new-line", "to-newest"] {
        assert!(panel.contains(&bounds(&mut r.vcx, name).center()), "{name}");
    }

    click(&mut r.vcx, "unread-mark-read");
    assert_eq!(r.marks(), (None, MessageId::new(41)));
    assert!(r.reading() && r.vcx.debug_bounds("to-newest").is_none());
}

/// The server keeps no read position of a thread the viewer does not follow:
/// it opens at the newest reply. A send from further up goes back there, with
/// a text and with a sticker, and so does the button.
#[gpui::test]
fn the_viewers_own_reply_scrolls_into_view(cx: &mut TestAppContext) {
    let mut r = open_thread(cx, None);
    set(&r.models, &mut r.vcx, 5, &[(1, "Cat", None)]);
    assert_eq!(r.marks(), (None, None));
    assert!(r.reading());

    r.scroll_up();
    assert!(r.vcx.debug_bounds("to-newest").is_some());
    r.vcx.simulate_input("count me in");
    r.vcx.simulate_keystrokes("enter");
    r.vcx.run_until_parked();
    assert!(r.reading(), "after a text");

    r.scroll_up();
    // Under "Create a poll": this test has no uploads.
    click(&mut r.vcx, "thread-plus");
    r.vcx.simulate_keystrokes("down down enter");
    r.vcx.run_until_parked();
    click(&mut r.vcx, "pick-sticker-0");
    assert_eq!(r.sent.stickers.borrow()[0].0, ch(THREAD));
    assert!(r.reading(), "after a sticker");

    r.scroll_up();
    click(&mut r.vcx, "to-newest");
    assert!(r.reading(), "with the button");
}
