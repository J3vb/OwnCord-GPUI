//! A person in another window than the main one, such as the call's own.

use super::*;

/// The call's own window.
struct Other;

impl Render for Other {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full()
    }
}

fn other(cx: &mut TestAppContext) -> VisualTestContext {
    let open = |_: &mut Window, cx: &mut App| cx.new(|_| Other);
    owncord_ui::testing::open_window(cx, size(px(400.), px(300.)), open).2
}

/// Runs the entry `label` of the menu of user 2 as a click in `vcx` does.
fn choose(vcx: &mut VisualTestContext, label: Key) {
    let label = Text::new(label).resolve();
    vcx.update(|window, cx| {
        let items = person_menu(person(2), cx);
        let item = items.iter().find(|i| i.label() == label.as_ref());
        item.unwrap().activate(window, cx);
    });
    vcx.run_until_parked();
}

/// A profile and the dialogs about a person open over the main window, which
/// comes to the front for them.
#[gpui::test]
fn a_person_in_another_window_opens_in_the_main_one(cx: &mut TestAppContext) {
    let mut b = Bench::new(cx);
    b.fake.moderator.set(true);
    let mut call = other(cx);
    let row = Bounds::new(point(px(360.), px(20.)), size(px(30.), px(30.)));
    call.update(|window, cx| open_profile(person(2), row, window, cx));
    call.run_until_parked();
    assert_eq!(b.shown(), Some(person(2)));
    let card = b.at("profile-card");
    assert!((card.center().x - px(500.)).abs() < px(2.), "{card:?}");
    assert_eq!(b.asked(), [Asked::Main]);
    b.click("profile-name");
    b.vcx.simulate_keystrokes("escape");
    assert_eq!(b.shown(), None);

    choose(&mut call, Key::PersonOpenProfile);
    assert_eq!(b.shown(), Some(person(2)));
    choose(&mut call, Key::PersonBlock);
    assert!(
        b.drawn("block-person-confirm"),
        "the question is in the main window"
    );
    b.fake.asked.borrow_mut().clear();
    choose(&mut call, Key::ModWarn);
    assert_eq!(b.asked(), [Asked::Main, Asked::Warn(person(2))]);
}

/// The main window shows another server: it turns to the one of that person,
/// or the card would go again at once.
#[gpui::test]
fn the_main_window_turns_to_that_person_s_server(cx: &mut TestAppContext) {
    let mut b = Bench::new(cx);
    let elsewhere = SessionId::new(4).unwrap();
    b.vcx.update(|_, cx| {
        fixtures::load(&b.models, elsewhere, 2, cx);
    });
    let shown = |b: &mut Bench| {
        let models = b.models.clone();
        b.vcx
            .update(|_, cx| models.read(cx).navigator.read(cx).session())
    };
    assert_eq!(shown(&mut b), Some(elsewhere));
    let mut call = other(cx);
    choose(&mut call, Key::PersonOpenProfile);
    assert_eq!(shown(&mut b), Some(session()));
    assert_eq!(b.shown(), Some(person(2)));
}
