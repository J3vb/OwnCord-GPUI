//! What opens a profile and a person's menu, and the mention they ask of
//! the message box.

use owncord_client::types::UserId;
use owncord_services::{People, Person, init_people, people_chat};

use super::*;

#[derive(Default)]
struct Opened(RefCell<Vec<(Person, Bounds<Pixels>)>>);

struct FakePeople(Rc<Opened>);

impl People for FakePeople {
    fn open(&self, person: Person, beside: Bounds<Pixels>, _: &mut gpui::Window, _: &mut App) {
        self.0.0.borrow_mut().push((person, beside));
    }

    fn menu(&self, person: Person, _: &App) -> Vec<owncord_ui::MenuItem> {
        let opened = Rc::clone(&self.0);
        vec![owncord_ui::MenuItem::new(
            owncord_ui::Text::new(owncord_ui::Key::PersonOpenProfile),
            move |_, _| {
                opened.0.borrow_mut().push((person, Bounds::default()));
            },
        )]
    }
}

fn someone(n: i64) -> Person {
    Person {
        session: session(),
        user: UserId::new(n).unwrap(),
    }
}

fn watched(vcx: &mut VisualTestContext) -> Rc<Opened> {
    let opened = Rc::new(Opened::default());
    let people = Rc::new(FakePeople(Rc::clone(&opened)));
    vcx.update(|_, cx| init_people(people, cx));
    opened
}

fn last(opened: &Opened) -> Option<(Person, Bounds<Pixels>)> {
    opened.0.borrow_mut().pop()
}

/// A click on a member's row, or on a message's name or picture, opens that
/// person's profile beside it.
#[gpui::test]
fn names_and_pictures_open_the_profile(cx: &mut TestAppContext) {
    let (_, _, mut vcx, _) = open_with_models(cx, size(px(1280.), px(720.)));
    let opened = watched(&mut vcx);
    click(&mut vcx, "member-3");
    let (person, beside) = last(&opened).unwrap();
    assert_eq!(person, someone(3));
    assert_eq!(beside.center().y, bounds(&mut vcx, "member-3").center().y);

    // The last messages are of user 1.
    for part in ["message-author", "author-picture"] {
        click(&mut vcx, part);
        let (person, beside) = last(&opened).unwrap();
        assert_eq!(person, someone(1), "{part}");
        assert_eq!(beside, bounds(&mut vcx, part), "{part}");
    }
}

/// A right click on a member opens their menu.
#[gpui::test]
fn a_member_has_a_menu(cx: &mut TestAppContext) {
    let (_, _, mut vcx, _) = open_with_models(cx, size(px(1280.), px(720.)));
    let opened = watched(&mut vcx);
    right_click(&mut vcx, "member-4");
    assert_eq!(last(&opened), None);
    vcx.simulate_keystrokes("down enter");
    vcx.run_until_parked();
    assert_eq!(last(&opened).unwrap().0, someone(4));
}

/// The name above a direct message opens the profile; a group's does not.
#[gpui::test]
fn the_name_above_a_dm_opens_the_profile(cx: &mut TestAppContext) {
    let (shell, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let opened = watched(&mut vcx);
    vcx.update(|_, cx| {
        let dms = vec![
            fixtures::dm(70, "fox", 2, "hi"),
            fixtures::group(71, "Hikers", Some(1), &[2, 3], "hello"),
        ];
        fixtures::set_dms(&models, session(), dms, cx);
    });
    let show = |vcx: &mut VisualTestContext, channel: i64| {
        vcx.update(|_, cx| {
            let n = models.read(cx).navigator.clone();
            n.update(cx, |n, cx| {
                n.open_channel(session(), ch(channel));
                cx.notify();
            });
        });
        vcx.run_until_parked();
        assert_eq!(open_channel(&shell, vcx), Some(ch(channel)));
    };
    show(&mut vcx, 70);
    click(&mut vcx, "main-title");
    assert_eq!(last(&opened).unwrap().0, someone(2));
    show(&mut vcx, 71);
    click(&mut vcx, "main-title");
    assert_eq!(last(&opened), None);
}

/// A mention goes in at the caret, a space apart, and is sent as that very
/// person; there is none where nobody can write.
#[gpui::test]
fn a_mention_lands_in_the_message_box(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let mention = |vcx: &mut VisualTestContext| {
        vcx.update(|window, cx| {
            let chat = people_chat(cx).unwrap();
            chat.mention(someone(2), window, cx);
        });
        vcx.run_until_parked();
    };
    commit(&shell, &mut vcx, "ask");
    mention(&mut vcx);
    assert_eq!(composer_text(&shell, &mut vcx), "ask @fox ");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert_eq!(sent.sends.borrow().last().unwrap().2.trim(), "ask <@2>");

    let can = |vcx: &mut VisualTestContext, person: Person| {
        vcx.update(|_, cx| people_chat(cx).unwrap().can_mention(person, cx))
    };
    assert!(can(&mut vcx, someone(2)));
    let elsewhere = Person {
        session: SessionId::new(9).unwrap(),
        ..someone(2)
    };
    assert!(!can(&mut vcx, elsewhere), "another server's person");
    posting(&models, &mut vcx, 300, (false, false), None);
    assert!(!can(&mut vcx, someone(2)), "read only");
    mention(&mut vcx);
    assert_eq!(composer_text(&shell, &mut vcx), "");
}
