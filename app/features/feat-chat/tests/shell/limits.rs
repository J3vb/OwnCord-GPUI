//! The ring in the message box: slow mode and the length limit (UI-52).

use std::time::{Duration, Instant};

use owncord_client::types::{ChannelRow, DeltaGroup, DeltaKind, MAX_MESSAGE_CHARS, Rev};

use super::*;

struct Rig {
    shell: Entity<ServerShell>,
    sent: Rc<Sent>,
    vcx: VisualTestContext,
    models: Entity<ViewModels>,
    rev: u64,
}

fn rig(cx: &mut TestAppContext) -> Rig {
    let (shell, sent, vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    Rig {
        shell,
        sent,
        vcx,
        models,
        rev: 10,
    }
}

impl Rig {
    fn apply(&mut self, kind: DeltaKind) {
        self.rev += 1;
        let group = DeltaGroup::new(session(), Rev(self.rev), vec![kind]);
        self.vcx.update(|_, cx| {
            self.models.update(cx, |m, cx| m.apply_group(group, cx));
        });
        self.vcx.run_until_parked();
    }

    /// `general` allows one message every `seconds`.
    fn slow_mode(&mut self, seconds: u32, bypass: Option<bool>) {
        let channels = fixtures::channels()
            .iter()
            .map(|c| {
                let mut c = ChannelRow::clone(c);
                if c.id == ch(1) {
                    c.slow_mode = seconds;
                    c.can_bypass_slow_mode = bypass;
                }
                std::sync::Arc::new(c)
            })
            .collect();
        self.apply(DeltaKind::ChannelTreeChanged { channels });
    }

    /// The server took a message `ago`.
    fn posted(&mut self, ago: Duration) {
        self.apply(DeltaKind::SlowModeStarted {
            channel: ch(1),
            at: Instant::now().checked_sub(ago).unwrap(),
        });
    }

    fn ring(&mut self) -> Option<String> {
        self.vcx
            .update(|_, cx| self.shell.read(cx).ring(cx).read(cx).label(cx))
    }

    fn shows(&mut self, name: &'static str) -> bool {
        self.vcx.debug_bounds(name).is_some()
    }

    fn enter(&mut self) {
        self.vcx.simulate_keystrokes("enter");
        self.vcx.run_until_parked();
    }
}

/// While slow mode holds the viewer back the ring counts down and Enter
/// keeps the text; once the wait is over the same text goes.
#[gpui::test]
fn slow_mode_counts_down_and_keeps_the_text(cx: &mut TestAppContext) {
    let mut r = rig(cx);
    r.slow_mode(600, Some(false));
    assert_eq!(r.ring(), None, "nothing was sent yet");
    r.posted(Duration::ZERO);
    assert_eq!(r.ring().as_deref(), Some("10m"));
    assert!(r.shows("composer-ring"));
    r.vcx.simulate_input("again");
    r.enter();
    assert!(r.sent.sends.borrow().is_empty());
    assert_eq!(composer_text(&r.shell, &mut r.vcx), "again");

    r.posted(Duration::from_secs(601));
    assert_eq!(r.ring(), None);
    r.enter();
    assert_eq!(r.sent.sends.borrow().len(), 1);
}

/// Slow mode that ends, or does not hold the viewer back, or of which the
/// server does not say so, never blocks a message.
#[gpui::test]
fn slow_mode_only_holds_back_who_it_applies_to(cx: &mut TestAppContext) {
    let mut r = rig(cx);
    r.posted(Duration::ZERO);
    for (n, (seconds, bypass)) in [(600, Some(true)), (600, None), (0, Some(false))]
        .into_iter()
        .enumerate()
    {
        r.slow_mode(seconds, bypass);
        assert_eq!(r.ring(), None);
        r.vcx.simulate_input("hi");
        r.enter();
        assert_eq!(r.sent.sends.borrow().len(), n + 1);
    }
}

/// The characters left show near the limit. Enter on a text that is too
/// long says by how much, until it is short enough.
#[gpui::test]
fn the_length_limit_shows_in_time(cx: &mut TestAppContext) {
    let mut r = rig(cx);
    commit(&r.shell, &mut r.vcx, &"a".repeat(MAX_MESSAGE_CHARS - 201));
    assert_eq!(r.ring(), None);
    commit(&r.shell, &mut r.vcx, &"a".repeat(59));
    assert_eq!(r.ring().as_deref(), Some("142"));
    commit(&r.shell, &mut r.vcx, &"a".repeat(143));
    assert_eq!(r.ring().as_deref(), Some("-1"));
    assert!(!r.shows("composer-too-long"), "not before Enter");
    r.enter();
    assert!(r.shows("composer-too-long"));
    assert!(r.sent.sends.borrow().is_empty());
    let (ring, box_) = (
        bounds(&mut r.vcx, "composer-ring"),
        bounds(&mut r.vcx, "composer"),
    );
    assert!(ring.left() > box_.left() && ring.right() < box_.right());

    r.vcx.simulate_keystrokes("backspace");
    r.vcx.run_until_parked();
    assert_eq!(r.ring().as_deref(), Some("0"));
    assert!(!r.shows("composer-too-long"));
    r.enter();
    assert_eq!(r.sent.sends.borrow().len(), 1);
    assert_eq!(r.ring(), None);
}

/// A message the client does not take says so over the box, with the text
/// kept, until the text changes or the line is closed.
#[gpui::test]
fn a_message_the_client_refuses_says_why(cx: &mut TestAppContext) {
    let mut r = rig(cx);
    r.sent.reject.set(Some(SendRejected::Busy));
    r.vcx.simulate_input("hi");
    r.enter();
    assert!(r.shows("composer-refused"));
    assert_eq!(composer_text(&r.shell, &mut r.vcx), "hi");
    r.vcx.simulate_input("!");
    r.vcx.run_until_parked();
    assert!(!r.shows("composer-refused"), "an edit answers it");

    r.sent.reject.set(Some(SendRejected::NoSession));
    r.enter();
    assert!(r.shows("composer-refused"));
    click(&mut r.vcx, "composer-refusal-close");
    assert!(!r.shows("composer-refused"));

    r.sent.reject.set(None);
    r.vcx
        .update(|window, cx| r.shell.read(cx).composer().clone().focus(window, cx));
    r.enter();
    assert_eq!(r.sent.sends.borrow().last().unwrap().2, "hi!");
    assert!(!r.shows("composer-refused"));
}
