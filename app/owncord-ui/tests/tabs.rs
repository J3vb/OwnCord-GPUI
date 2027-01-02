//! The tabs with a line under the chosen one.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

use gpui::{
    AppContext as _, Context, FocusHandle, InteractiveElement as _, IntoElement, Modifiers,
    ParentElement as _, Render, StatefulInteractiveElement as _, Styled as _, TestAppContext,
    Window, div, px, size,
};
use owncord_ui::tabs::TabLook;
use owncord_ui::{Key, Text};

struct Page {
    look: TabLook,
    second: bool,
    focus: FocusHandle,
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = self.look;
        let tab = |second: bool, id, label| {
            look.tab(id, Text::new(label), self.second == second, cx)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.second = second;
                    cx.notify();
                }))
        };
        div().size_full().track_focus(&self.focus).child(
            look.strip(cx)
                .child(tab(false, "first", Key::ModReports))
                .child(tab(true, "second", Key::ModAppeals)),
        )
    }
}

/// A click and the keyboard choose a tab, and choosing one does not move the
/// others: the line's room is there all the time.
#[gpui::test]
fn a_tab_is_chosen_by_click_and_by_key_without_a_jump(cx: &mut TestAppContext) {
    owncord_ui::testing::init(cx);
    for look in [TabLook::Queue, TabLook::Gallery, TabLook::SignIn] {
        let (page, _, mut vcx) =
            owncord_ui::testing::open_window(cx, size(px(400.), px(100.)), |window, cx| {
                let focus = cx.focus_handle();
                window.focus(&focus, cx);
                cx.new(|_| Page {
                    look,
                    second: false,
                    focus,
                })
            });
        vcx.run_until_parked();
        let first = vcx.debug_bounds("first").unwrap();
        let second = vcx.debug_bounds("second").unwrap();
        assert_eq!(first.size.height, second.size.height);
        vcx.simulate_click(second.center(), Modifiers::none());
        assert!(vcx.read_entity(&page, |p, _| p.second));
        assert_eq!(vcx.debug_bounds("first").unwrap(), first);
        assert_eq!(vcx.debug_bounds("second").unwrap(), second);
        for key in ["tab", "enter"] {
            vcx.simulate_keystrokes(key);
            let keystroke = gpui::Keystroke::parse(key).unwrap();
            vcx.simulate_event(gpui::KeyUpEvent { keystroke });
        }
        assert!(!vcx.read_entity(&page, |p, _| p.second), "{look:?}");
    }
}
