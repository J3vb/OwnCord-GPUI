//! The message box does the same in the main pane, the thread panel and the
//! DM popup.

use owncord_client::types::{DeltaKind, Rev};
use owncord_viewmodel::Navigator;

use super::*;

#[derive(Clone, Copy, Debug)]
enum Place {
    Main,
    Thread,
    Popup,
}

impl Place {
    fn channel(self) -> ChannelId {
        ch(match self {
            Self::Main => 2,
            Self::Thread => 50,
            Self::Popup => 100,
        })
    }

    fn show(self, n: &mut Navigator) {
        let channel = self.channel();
        let shown = match self {
            Self::Main => n.open_channel(session(), channel),
            Self::Thread => n.open_thread(channel),
            Self::Popup => n.open_dm_popup(channel),
        };
        assert!(shown, "{self:?}");
    }

    fn hide(self, n: &mut Navigator) {
        let hidden = match self {
            Self::Main => n.open_channel(session(), ch(fixtures::GENERAL)),
            Self::Thread => n.close_thread(),
            Self::Popup => n.minimise_dm(),
        };
        assert!(hidden, "{self:?}");
    }

    /// The text and the placeholder of its box.
    fn texts(self, s: &ServerShell, cx: &App) -> [String; 2] {
        let composer = match self {
            Self::Main => s.composer(),
            Self::Thread => s.thread_panel().read(cx).composer(),
            Self::Popup => s.dock().read(cx).composer(),
        };
        [composer.value(cx), composer.placeholder(cx)].map(|t| t.to_string())
    }
}

fn go(
    models: &Entity<ViewModels>,
    vcx: &mut VisualTestContext,
    place: Place,
    to: fn(Place, &mut Navigator),
) {
    vcx.update(|_, cx| {
        let navigator = models.read(cx).navigator.clone();
        navigator.update(cx, |n, cx| {
            to(place, n);
            cx.notify();
        });
    });
    vcx.run_until_parked();
}

/// Typing is told and kept as the draft, a draft that comes back is neither
/// told nor lost, an edit ends with the conversation, a lock takes nothing,
/// and what is sent goes to the conversation shown.
#[gpui::test]
fn the_box_does_the_same_in_every_pane(cx: &mut TestAppContext) {
    for place in [Place::Main, Place::Thread, Place::Popup] {
        let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
        let vcx = &mut vcx;
        thread_delta(&models, vcx, 2, vec![map_vote(false)]);
        vcx.update(|_, cx| {
            let dm = fixtures::dm(100, "ann", 2, "hello");
            fixtures::set_dms(&models, session(), vec![dm], cx);
        });
        let at = place.channel();
        go(&models, vcx, place, Place::show);
        let snapshot = DeltaKind::WindowSnapshot {
            window: WindowKey(at),
            rev: Rev(3),
            rows: fixtures::messages(at.get(), 12),
            stale: false,
        };
        apply(&models, vcx, 3, snapshot);
        let editing = |vcx: &mut VisualTestContext| vcx.read_entity(&shell, |s, _| s.editing());
        let texts =
            |vcx: &mut VisualTestContext| vcx.read_entity(&shell, |s, cx| place.texts(s, cx));

        vcx.simulate_keystrokes("up");
        assert!(editing(vcx).is_some(), "{place:?}");
        go(&models, vcx, place, Place::hide);
        assert_eq!(editing(vcx), None, "{place:?}: the edit went with it");
        go(&models, vcx, place, Place::show);
        assert_eq!(editing(vcx), None, "{place:?}");

        vcx.simulate_input("ha");
        assert_eq!(sent.typing.borrow().as_slice(), [at, at], "{place:?}");
        let kept = (sent.drafts.borrow().last()).map(|(c, d)| (*c, d.text.clone()));
        assert_eq!(kept, Some((at, "ha".into())), "{place:?}");
        go(&models, vcx, place, Place::hide);
        assert_eq!(texts(vcx)[0], "", "{place:?}");
        go(&models, vcx, place, Place::show);
        assert_eq!(texts(vcx)[0], "ha", "{place:?}: the draft is back");
        assert_eq!(sent.typing.borrow().len(), 2, "{place:?}: nobody typed");

        posting(&models, vcx, 4, (false, false), Some(4_102_444_800_000));
        let locked = "You can't send messages until 2100-01-01 00:00";
        assert_eq!(texts(vcx), ["ha", locked], "{place:?}");
        vcx.simulate_input("x");
        vcx.simulate_keystrokes("enter");
        assert!(sent.sends.borrow().is_empty(), "{place:?}");
        posting(&models, vcx, 5, (true, true), None);
        assert_ne!(texts(vcx)[1], locked, "{place:?}");

        vcx.simulate_input("!");
        vcx.simulate_keystrokes("enter");
        let went = sent.sends.borrow().clone();
        assert_eq!(went, [(session(), at, "ha!".to_owned())], "{place:?}");
        assert_eq!(texts(vcx)[0], "", "{place:?}");
        assert_eq!(
            sent.typing.borrow().len(),
            3,
            "{place:?}: a send is no typing"
        );
    }
}
