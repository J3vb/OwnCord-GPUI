//! Ctrl+/ and Ctrl+, over the server's screen (UI-142).

#![allow(clippy::unwrap_used, reason = "G-071: helpers are not #[test] fns")]

mod common;

use std::rc::Rc;

use common::{Actions, Fake, fake, session};
use feat_settings::Shortcuts;
use gpui::{
    AppContext as _, Context, Entity, FocusHandle, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, Styled as _, TestAppContext, VisualTestContext, Window, div, px,
    size,
};
use owncord_client::SettingValue;
use owncord_client::settings::registry;
use owncord_ui::OverlayHost;
use owncord_ui::chrome::SHELL_CONTEXT;
use owncord_viewmodel::{TimeZone, ViewModels, fixtures};

/// The server's screen: something with the focus in it, and its dialogs.
struct Screen {
    focus: FocusHandle,
    dialogs: Entity<OverlayHost>,
    list: Entity<Shortcuts>,
}

struct Dialog;

impl Render for Dialog {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size(px(100.))
    }
}

impl Render for Screen {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .relative()
            .size_full()
            .child(
                div()
                    .key_context(SHELL_CONTEXT)
                    .size_full()
                    .child(div().track_focus(&self.focus))
                    .child(self.dialogs.clone()),
            )
            .child(self.list.clone())
    }
}

fn open(
    height: f32,
    cx: &mut TestAppContext,
) -> (
    Entity<Screen>,
    Rc<Fake>,
    Entity<ViewModels>,
    VisualTestContext,
) {
    owncord_ui::testing::init(cx);
    cx.update(feat_settings::actions::bind_keys);
    let fake = Rc::new(fake());
    let models = cx.update(|cx| {
        let models = cx.new(|cx| ViewModels::new(cx, TimeZone::UTC, Rc::new(|_| {})));
        fixtures::load(&models, session(), 12, cx);
        models
    });
    let list = cx.update(|cx| Shortcuts::start(&models, Rc::new(Actions(Rc::clone(&fake))), cx));
    let (screen, _, vcx) =
        owncord_ui::testing::open_window(cx, size(px(900.), px(height)), move |window, cx| {
            cx.new(|cx| {
                let focus = cx.focus_handle();
                window.focus(&focus, cx);
                Screen {
                    focus,
                    dialogs: cx.new(OverlayHost::new),
                    list,
                }
            })
        });
    vcx.run_until_parked();
    (screen, fake, models, vcx)
}

fn shown(vcx: &mut VisualTestContext) -> bool {
    vcx.run_until_parked();
    vcx.debug_bounds("shortcut-list").is_some()
}

fn keys_up(vcx: &mut VisualTestContext) {
    vcx.simulate_event(gpui::KeyUpEvent {
        keystroke: gpui::Keystroke::parse("ctrl-/").unwrap(),
    });
}

/// Ctrl+/ opens the list and closes it again, once it was let go; Escape and
/// the X close it too. The focus goes back to what had it.
#[gpui::test]
fn ctrl_slash_opens_and_closes_the_list(cx: &mut TestAppContext) {
    let (screen, _, _, mut vcx) = open(900., cx);
    let focused = |vcx: &mut VisualTestContext| {
        vcx.update(|window, cx| screen.read(cx).focus.is_focused(window))
    };
    vcx.simulate_keystrokes("ctrl-/");
    assert!(shown(&mut vcx));
    assert!(!focused(&mut vcx));
    vcx.simulate_keystrokes("ctrl-/");
    assert!(shown(&mut vcx), "still held");
    keys_up(&mut vcx);
    vcx.simulate_keystrokes("ctrl-/");
    assert!(!shown(&mut vcx));
    assert!(focused(&mut vcx));

    vcx.simulate_keystrokes("ctrl-/ escape");
    assert!(!shown(&mut vcx));
    vcx.simulate_keystrokes("ctrl-/");
    assert!(shown(&mut vcx));
    let x = vcx.debug_bounds("shortcut-list-close").unwrap().center();
    vcx.simulate_click(x, gpui::Modifiers::none());
    assert!(!shown(&mut vcx));
    assert!(focused(&mut vcx));
}

/// Edge case: a dialog over the screen keeps the keys, and so does the list.
#[gpui::test]
fn a_dialog_keeps_both_shortcuts_away(cx: &mut TestAppContext) {
    let (screen, _, models, mut vcx) = open(900., cx);
    let settings = |vcx: &mut VisualTestContext| {
        vcx.run_until_parked();
        vcx.update(|_, cx| models.read(cx).navigator.read(cx).settings())
    };
    let dialogs = vcx.read_entity(&screen, |s, _| s.dialogs.clone());
    vcx.update(|window, cx| {
        let dialog = cx.new(|_| Dialog);
        owncord_ui::dialog::present(&dialogs, &dialog, window, cx);
    });
    vcx.run_until_parked();
    vcx.simulate_keystrokes("ctrl-/ ctrl-,");
    assert!(!shown(&mut vcx));
    assert_eq!(settings(&mut vcx), None);

    vcx.simulate_keystrokes("escape");
    vcx.simulate_keystrokes("ctrl-/");
    assert!(shown(&mut vcx));
    vcx.simulate_keystrokes("ctrl-,");
    assert_eq!(settings(&mut vcx), None, "not from under the list");
    vcx.simulate_keystrokes("escape ctrl-,");
    assert!(settings(&mut vcx).is_some());
}

/// The list shows the voice keys as they are set, no row without a key, and
/// scrolls with the keys where it does not fit.
#[gpui::test]
fn the_list_follows_the_voice_keys_and_scrolls(cx: &mut TestAppContext) {
    let (_, fake, _, mut vcx) = open(320., cx);
    vcx.simulate_keystrokes("ctrl-/");
    assert!(shown(&mut vcx));
    let top = |vcx: &mut VisualTestContext, name| vcx.debug_bounds(name).map(|b| b.top());
    assert!(top(&mut vcx, "shortcut-Mute").is_some());
    assert!(top(&mut vcx, "shortcut-Quick switcher").is_none(), "no key");
    let first = top(&mut vcx, "shortcut-Keyboard shortcuts").unwrap();
    vcx.simulate_keystrokes("down");
    vcx.run_until_parked();
    let after = top(&mut vcx, "shortcut-Keyboard shortcuts").unwrap();
    assert!(after < first, "{after} {first}");
    assert!(top(&mut vcx, "shortcut-Disconnect from voice").is_none());
    vcx.simulate_keystrokes("home escape");

    let key = SettingValue::Int(0x48);
    fake.store.set(registry::DISCONNECT_KEY, key).unwrap();
    vcx.simulate_keystrokes("ctrl-/");
    assert!(shown(&mut vcx));
    assert!(top(&mut vcx, "shortcut-Disconnect from voice").is_some());
}
