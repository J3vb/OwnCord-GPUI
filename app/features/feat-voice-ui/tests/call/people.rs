//! The people of a call open their profile and their menu.

use gpui::Bounds;
use owncord_services::{HidePanel, People, Person, init_people};
use owncord_ui::{Key, MenuItem, Text};

use super::*;

#[derive(Default)]
struct Opened {
    cards: RefCell<Vec<(Person, Bounds<Pixels>)>>,
    menus: RefCell<Vec<Person>>,
}

struct FakePeople(Rc<Opened>);

impl People for FakePeople {
    fn open(&self, person: Person, beside: Bounds<Pixels>, _: &mut Window, _: &mut App) {
        self.0.cards.borrow_mut().push((person, beside));
    }
    fn panel(&self, _: Person, _: HidePanel, _: &mut Window, _: &mut App) -> Option<AnyView> {
        None
    }
    fn menu(&self, person: Person, _: &App) -> Vec<MenuItem> {
        self.0.menus.borrow_mut().push(person);
        vec![MenuItem::new(Text::new(Key::PersonOpenProfile), |_, _| {})]
    }
}

fn who(n: i64) -> Person {
    Person {
        session: session(),
        user: user(n),
    }
}

pub(super) fn right_click(c: &mut Call, name: &'static str) {
    let at = c.center(name);
    c.vcx
        .simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
    c.vcx
        .simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
    c.vcx.run_until_parked();
}

/// Somebody without video opens their profile with a click and their menu
/// with a right click; a video's own menu has the profile too.
#[gpui::test]
fn people_in_a_call_open_their_profile(cx: &mut TestAppContext) {
    let mut c = Call::standard(cx);
    let opened = Rc::new(Opened::default());
    let people = Rc::new(FakePeople(Rc::clone(&opened)));
    c.vcx.update(|_, cx| init_people(people, cx));

    c.click("tile-person-5");
    let (person, beside) = opened.cards.borrow_mut().pop().unwrap();
    assert_eq!(person, who(5));
    assert!(beside.contains(&c.center("tile-person-5")));

    right_click(&mut c, "tile-person-5");
    assert_eq!(opened.menus.borrow().last(), Some(&who(5)));
    c.vcx.simulate_keystrokes("escape");
    c.vcx.run_until_parked();

    right_click(&mut c, "tile-camera-2");
    // Under the mute of their voice.
    c.vcx.simulate_keystrokes("down down enter");
    c.vcx.run_until_parked();
    assert_eq!(opened.cards.borrow_mut().pop().unwrap().0, who(2));
}
