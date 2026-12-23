//! Typing with nothing selected, and Page Up and Page Down (D-278).

use super::*;

struct Rig {
    shell: Entity<ServerShell>,
    models: Entity<ViewModels>,
    vcx: VisualTestContext,
}

fn rig(cx: &mut TestAppContext, rows: usize) -> Rig {
    owncord_ui::testing::init(cx);
    cx.update(feat_chat::actions::bind_keys);
    let models = cx.update(|cx| {
        let m = cx.new(|cx| ViewModels::new(cx, TimeZone::UTC, Rc::new(|_| {})));
        fixtures::load(&m, session(), rows, cx);
        m
    });
    let m = models.clone();
    let chat = Chat(Rc::new(Sent::default()));
    let (shell, _, vcx) =
        owncord_ui::testing::open_window(cx, size(px(1280.), px(720.)), move |w, cx| {
            cx.new(|cx| ServerShell::new(m, Rc::new(chat), w, cx))
        });
    vcx.run_until_parked();
    Rig { shell, models, vcx }
}

impl Rig {
    /// A click on the chat takes the focus out of the message box.
    fn click_chat(&mut self) {
        let list = bounds(&mut self.vcx, "main-pane");
        self.vcx
            .simulate_click(list.center(), gpui::Modifiers::default());
        self.vcx.run_until_parked();
        assert!(!self.in_composer());
    }

    fn in_composer(&mut self) -> bool {
        self.vcx
            .update(|w, cx| self.shell.read(cx).composer().is_focused(w, cx))
    }

    fn text(&mut self) -> String {
        composer_text(&self.shell, &mut self.vcx)
    }

    fn at_bottom(&mut self) -> bool {
        self.vcx
            .update(|_, cx| self.models.read(cx).navigator.read(cx).main_at_bottom())
    }

    fn keys(&mut self, keys: &str) {
        self.vcx.simulate_keystrokes(keys);
        self.vcx.run_until_parked();
    }
}

#[gpui::test]
fn typing_with_nothing_selected_goes_to_the_message_box(cx: &mut TestAppContext) {
    let mut r = rig(cx, 12);
    r.click_chat();
    // Neither a space nor a shortcut starts a message.
    r.keys("space ctrl-j");
    assert!(!r.in_composer());
    r.vcx.simulate_input("hi there");
    r.vcx.run_until_parked();
    assert!(r.in_composer());
    assert_eq!(r.text(), "hi there");
}

/// A locked box takes no letter typed elsewhere either.
#[gpui::test]
fn typing_with_nothing_selected_leaves_a_locked_box_alone(cx: &mut TestAppContext) {
    let mut r = rig(cx, 12);
    posting(&r.models, &mut r.vcx, 2, (false, true), None);
    r.click_chat();
    r.vcx.simulate_input("hi");
    r.vcx.run_until_parked();
    assert!(!r.in_composer());
    assert_eq!(r.text(), "");
}

/// Another field keeps what is typed in it.
#[gpui::test]
fn typing_in_a_field_stays_there(cx: &mut TestAppContext) {
    let mut r = rig(cx, 12);
    r.keys("ctrl-k");
    r.vcx.simulate_input("ge");
    r.vcx.run_until_parked();
    assert!(!r.in_composer());
    assert_eq!(r.text(), "");
}

#[gpui::test]
fn page_keys_scroll_the_chat_also_while_typing(cx: &mut TestAppContext) {
    let mut r = rig(cx, 200);
    r.vcx.simulate_input("half");
    assert!(r.at_bottom());
    r.keys("pageup");
    assert!(!r.at_bottom());
    r.keys("pagedown");
    assert!(r.at_bottom());
    assert!(r.in_composer(), "the message box keeps the focus");
    r.click_chat();
    r.keys("pageup");
    assert!(!r.at_bottom());
    r.keys("ctrl-pagedown");
    assert!(!r.at_bottom());
    assert_eq!(r.text(), "half");
}

/// The arrow keys move through the emoji of the picker, over the headings,
/// and Enter picks the one they are on; typing starts over.
#[gpui::test]
fn the_arrow_keys_pick_an_emoji(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    hover(&mut vcx, "message-row-9");
    click(&mut vcx, "hover-react-9");
    let picker = vcx
        .read_entity(&shell, |s, _| s.reaction_picker().cloned())
        .unwrap();
    let mut press = |keys: &str| {
        vcx.simulate_keystrokes(keys);
        vcx.run_until_parked();
        vcx.read_entity(&picker, |p, _| p.active())
    };
    assert_eq!(press("right"), None, "that is the search field's key");
    assert_eq!(press("down"), Some(0));
    assert_eq!(press("left"), Some(0));
    assert_eq!(press("down right right"), Some(10));
    assert_eq!(press("up"), Some(2));
    assert_eq!(press("up"), None);
    assert_eq!(press("down down"), Some(8));
    vcx.simulate_input("thumbs");
    vcx.run_until_parked();
    assert_eq!(vcx.read_entity(&picker, |p, _| p.active()), None);
    vcx.simulate_keystrokes("down right enter");
    vcx.run_until_parked();
    assert!(vcx.read_entity(&shell, |s, _| s.reaction_picker().is_none()));
    assert_eq!(
        sent.actions.borrow().last().unwrap().2,
        react("\u{1F44E}", owncord_client::types::ReactionAction::Add)
    );
}
