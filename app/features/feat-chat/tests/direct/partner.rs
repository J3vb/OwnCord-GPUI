//! The people of a conversation: the profile and the menu of a group's
//! member, and what the menu of a 1:1 conversation offers about its partner.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{App, Bounds, Pixels, TestAppContext, px, size};
use owncord_services::{HidePanel, People, Person, init_people};
use owncord_ui::{Key, MenuItem, Text, UserText};
use owncord_viewmodel::fixtures;

use super::groups::{group, labels, open_group};
use super::{DM, Rig, open_rows};

const GROUP: i64 = 200;

/// Whose profile opened, in order.
type Opened = Rc<RefCell<Vec<i64>>>;

/// The people of the sample server, with a menu as the real one has it;
/// calls do not work.
struct Sample(Opened);

impl People for Sample {
    fn open(&self, person: Person, _: Bounds<Pixels>, _: &mut gpui::Window, _: &mut App) {
        self.0.borrow_mut().push(person.user.get());
    }

    fn panel(
        &self,
        _: Person,
        _: HidePanel,
        _: &mut gpui::Window,
        _: &mut App,
    ) -> Option<gpui::AnyView> {
        None
    }

    fn menu(&self, person: Person, _: &App) -> Vec<MenuItem> {
        if person.user.get() > 5 {
            return Vec::new();
        }
        let opened = Rc::clone(&self.0);
        let entry = |key| MenuItem::new(Text::new(key), |_, _| {});
        vec![
            // A name can be the word of an entry.
            MenuItem::header(Text::new(Key::PersonMenu), UserText::new("Call".to_owned())),
            MenuItem::new(Text::new(Key::PersonOpenProfile), move |_, _| {
                opened.borrow_mut().push(person.user.get());
            }),
            entry(Key::PersonMention),
            entry(Key::PersonCall)
                .detail(Some("You blocked them".into()))
                .disabled(true),
            entry(Key::PersonBlock).danger(),
        ]
    }
}

fn watch(r: &mut Rig) -> Opened {
    let opened = Opened::default();
    let people = Rc::new(Sample(Rc::clone(&opened)));
    r.vcx.update(|_, cx| init_people(people, cx));
    r.shell.update(&mut r.vcx, |_, cx| cx.notify());
    r.vcx.run_until_parked();
    opened
}

/// The menu of a 1:1 conversation has the partner's profile, a call and the
/// block, greyed with the reason as in their own menu; a group has none.
#[gpui::test]
fn the_menu_of_a_chat_has_its_partner(cx: &mut TestAppContext) {
    let trip = group(Some(1), "Trip", &[2, 3]);
    let mut r = open_group(cx, size(px(1280.), px(720.)), trip);
    let opened = watch(&mut r);
    let menu = r.dm_menu(DM);
    assert_eq!(
        labels(&menu),
        ["Mute conversation", "Profile", "Call", "Block", "Close DM"]
    );
    let call = menu.iter().find(|i| i.label() == "Call").unwrap();
    assert!(!call.is_enabled());
    assert_eq!(call.detail_text(), Some("You blocked them"));
    r.pick(&menu, "Profile");
    assert_eq!(*opened.borrow(), [2]);
    assert!(!labels(&r.dm_menu(GROUP)).contains(&"Profile"));
}

/// Somebody who left the server has no profile: their conversation keeps
/// its own entries.
#[gpui::test]
fn a_partner_who_left_has_no_entries(cx: &mut TestAppContext) {
    let gone = fixtures::dm(DM, "gone", 99, "hi");
    let mut r = open_rows(cx, size(px(1280.), px(720.)), vec![gone]);
    watch(&mut r);
    let menu = r.dm_menu(DM);
    assert_eq!(labels(&menu), ["Mute conversation", "Close DM"]);
}

/// A press on somebody in a group opens their profile, the "…" button only
/// the owner's menu; a right click has both. The rows are one stop for Tab.
#[gpui::test]
fn the_people_of_a_group_open_their_profile(cx: &mut TestAppContext) {
    let trip = group(Some(1), "Trip", &[2, 3]);
    let mut r = open_group(cx, size(px(1280.), px(720.)), trip);
    let opened = watch(&mut r);
    r.click("group-member-2");
    assert_eq!(*opened.borrow(), [2]);
    r.click("group-member-actions-3");
    assert_eq!(*opened.borrow(), [2], "the button is not the row");
    r.press("escape");

    let on_row = |r: &mut Rig| {
        let rows = (r.vcx).update(|w, cx| r.shell.read(cx).rows_with_keyboard(w));
        rows == Some("members")
    };
    let found = (0..40).any(|_| {
        r.press("tab");
        on_row(&mut r)
    });
    assert!(found, "Tab reaches the people");
    r.press("home down down enter");
    assert_eq!(*opened.borrow(), [2, 3]);
    // Their own menu comes first.
    r.press("shift-f10 down enter");
    assert_eq!(*opened.borrow(), [2, 3, 3]);
    r.click("group-member-1");
    assert_eq!(*opened.borrow(), [2, 3, 3, 1], "the viewer too");
}
