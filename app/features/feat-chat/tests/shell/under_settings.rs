//! The shell under the open settings window leaves the keyboard there.

use gpui::{Context, FocusHandle, InteractiveElement as _, IntoElement, Render, Window, div};
use gpui::{ParentElement as _, Styled as _};
use owncord_viewmodel::SettingsTab;

use super::*;

/// The shell with a control of the settings window over it.
pub(super) struct Covered {
    pub(super) shell: Entity<ServerShell>,
    pub(super) control: FocusHandle,
    disabled: bool,
}

impl Render for Covered {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let control = div().absolute().size(px(20.));
        div()
            .size_full()
            .child(self.shell.clone())
            .child(if self.disabled {
                control
            } else {
                control.track_focus(&self.control)
            })
    }
}

type View = (Entity<Covered>, Entity<ViewModels>, VisualTestContext);

/// The shell with the control beside it, before the settings open.
pub(super) fn beside_a_control(cx: &mut TestAppContext) -> View {
    owncord_ui::testing::init(cx);
    cx.update(feat_chat::actions::bind_keys);
    let models = cx.update(|cx| {
        let m = cx.new(|cx| ViewModels::new(cx, TimeZone::UTC, Rc::new(|_| {})));
        fixtures::load(&m, session(), 12, cx);
        m
    });
    let m = models.clone();
    let (view, _, mut vcx) =
        owncord_ui::testing::open_window(cx, size(px(1280.), px(720.)), move |w, cx| {
            let chat = Chat(Rc::new(Sent::default()));
            let shell = cx.new(|cx| ServerShell::new(m, Rc::new(chat), w, cx));
            cx.new(|cx| Covered {
                shell,
                control: cx.focus_handle(),
                disabled: false,
            })
        });
    vcx.run_until_parked();
    (view, models, vcx)
}

/// Opens the settings, whose control takes the keyboard.
pub(super) fn open_settings((view, models, vcx): &mut View) {
    vcx.update(|window, cx| {
        models.read(cx).navigator.clone().update(cx, |n, cx| {
            n.open_settings(SettingsTab::PrivacySafety);
            cx.notify();
        });
        window.focus(&view.read(cx).control.clone(), cx);
    });
    vcx.run_until_parked();
}

fn covered(cx: &mut TestAppContext) -> View {
    let mut open = beside_a_control(cx);
    open_settings(&mut open);
    open
}

/// Edge case: the control that had the keyboard is gone. Nothing typed then
/// lands in the message box behind the settings.
#[gpui::test]
fn a_lost_focus_does_not_go_to_the_chat_behind_the_settings(cx: &mut TestAppContext) {
    let (view, models, mut vcx) = covered(cx);
    let text = |vcx: &mut VisualTestContext| {
        let shell = vcx.read_entity(&view, |v, _| v.shell.clone());
        composer_text(&shell, vcx)
    };
    let disable = |vcx: &mut VisualTestContext| {
        view.update(vcx, |v, cx| {
            v.disabled = true;
            cx.notify();
        });
        vcx.run_until_parked();
    };
    disable(&mut vcx);
    vcx.simulate_input("hello");
    vcx.run_until_parked();
    assert_eq!(text(&mut vcx), "");

    // Without the settings the shell takes it, as before.
    view.update_in(&mut vcx, |v, window, cx| {
        v.disabled = false;
        window.focus(&v.control, cx);
        cx.notify();
    });
    vcx.run_until_parked();
    vcx.update(|_, cx| {
        models.read(cx).navigator.clone().update(cx, |n, cx| {
            n.close_settings();
            cx.notify();
        });
    });
    disable(&mut vcx);
    vcx.simulate_input("hello");
    vcx.run_until_parked();
    assert_eq!(text(&mut vcx), "hello");
}

/// Edge case: another channel opens behind the settings, as when the open
/// one was deleted.
#[gpui::test]
fn a_channel_that_opens_behind_the_settings_takes_no_focus(cx: &mut TestAppContext) {
    let (view, models, mut vcx) = covered(cx);
    vcx.update(|_, cx| {
        let other = {
            let m = models.read(cx);
            let open = m.navigator.read(cx).main_channel();
            let tree = m.shown_tree().read(cx);
            (tree.text_channels().into_iter())
                .find(|id| Some(*id) != open)
                .unwrap()
        };
        models.read(cx).navigator.clone().update(cx, |n, cx| {
            n.open_channel(session(), other);
            cx.notify();
        });
    });
    vcx.run_until_parked();
    let kept = vcx.update(|window, cx| {
        let v = view.read(cx);
        assert!(!v.shell.read(cx).composer().is_focused(window, cx));
        v.control.is_focused(window)
    });
    assert!(kept);
}
