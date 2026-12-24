//! What opens a profile and a person's menu, and the mention they ask of
//! the message box.

use owncord_client::types::UserId;
use owncord_services::{HidePanel, People, Person, init_people, people_chat};

use gpui::{InteractiveElement as _, Styled as _};

use super::*;

#[derive(Default)]
pub(super) struct Opened {
    cards: RefCell<Vec<(Person, Bounds<Pixels>)>>,
    /// Whose panel was asked for last, and what hides it.
    panel: RefCell<Option<(Person, HidePanel)>>,
}

struct FakePanel;

impl gpui::Render for FakePanel {
    fn render(
        &mut self,
        _: &mut gpui::Window,
        _: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        gpui::div()
            .debug_selector(|| "profile-panel".into())
            .size_full()
    }
}

struct FakePeople(Rc<Opened>);

impl People for FakePeople {
    fn open(&self, person: Person, beside: Bounds<Pixels>, _: &mut gpui::Window, _: &mut App) {
        self.0.cards.borrow_mut().push((person, beside));
    }

    fn panel(
        &self,
        person: Person,
        hide: HidePanel,
        _: &mut gpui::Window,
        cx: &mut App,
    ) -> Option<gpui::AnyView> {
        *self.0.panel.borrow_mut() = Some((person, hide));
        Some(cx.new(|_| FakePanel).into())
    }

    fn menu(&self, person: Person, _: &App) -> Vec<owncord_ui::MenuItem> {
        let opened = Rc::clone(&self.0);
        vec![owncord_ui::MenuItem::new(
            owncord_ui::Text::new(owncord_ui::Key::PersonOpenProfile),
            move |_, _| {
                opened.cards.borrow_mut().push((person, Bounds::default()));
            },
        )]
    }
}

pub(super) fn someone(n: i64) -> Person {
    Person {
        session: session(),
        user: UserId::new(n).unwrap(),
    }
}

pub(super) fn watched(vcx: &mut VisualTestContext) -> Rc<Opened> {
    let opened = Rc::new(Opened::default());
    let people = Rc::new(FakePeople(Rc::clone(&opened)));
    vcx.update(|_, cx| init_people(people, cx));
    opened
}

pub(super) fn last(opened: &Opened) -> Option<(Person, Bounds<Pixels>)> {
    opened.cards.borrow_mut().pop()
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

/// Beside a 1:1 direct message stands the profile of the other person in
/// place of the member list; the name above it, the top bar's button and the
/// panel's own close hide it (UI-87). A group and a channel keep their lists.
#[gpui::test]
fn a_dm_has_the_profile_beside_it(cx: &mut TestAppContext) {
    let (shell, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let opened = watched(&mut vcx);
    vcx.update(|_, cx| {
        let dms = vec![
            fixtures::dm(70, "fox", 2, "hi"),
            fixtures::dm(72, "gone", 99, "hi"),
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
    let shown = |vcx: &mut VisualTestContext| {
        ["profile-panel", "member-list"].map(|part| vcx.debug_bounds(part).is_some())
    };
    assert_eq!(shown(&mut vcx), [false, true]);
    show(&mut vcx, 70);
    assert_eq!(shown(&mut vcx), [true, false]);
    let (person, hide) = opened.panel.borrow().clone().unwrap();
    assert_eq!(person, someone(2));
    assert_eq!(bounds(&mut vcx, "profile-panel").size.width, px(340.));

    click(&mut vcx, "main-title");
    assert_eq!(shown(&mut vcx), [false, false]);
    click(&mut vcx, "toggle-members");
    assert_eq!(shown(&mut vcx), [true, false]);
    vcx.update(|window, cx| hide(window, cx));
    vcx.run_until_parked();
    assert_eq!(shown(&mut vcx), [false, false]);
    click(&mut vcx, "main-title");

    show(&mut vcx, 71);
    assert_eq!(shown(&mut vcx), [false, true]);
    // Somebody who left the server has no profile to show.
    show(&mut vcx, 72);
    assert_eq!(shown(&mut vcx), [false, true]);
    assert_eq!(last(&opened), None);
}

/// In a narrow window the profile lies over the messages, and hiding it
/// leaves the choice for wide windows alone.
#[gpui::test]
fn the_profile_folds_like_the_member_list(cx: &mut TestAppContext) {
    let (_, _, mut vcx, models) = open_with_models(cx, size(px(1000.), px(720.)));
    let opened = watched(&mut vcx);
    vcx.update(|_, cx| {
        fixtures::set_dms(
            &models,
            session(),
            vec![fixtures::dm(70, "fox", 2, "hi")],
            cx,
        );
        let n = models.read(cx).navigator.clone();
        n.update(cx, |n, cx| {
            n.open_channel(session(), ch(70));
            cx.notify();
        });
    });
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("profile-panel").is_none());
    click(&mut vcx, "main-title");
    assert!(vcx.debug_bounds("profile-panel").is_some());
    let (_, hide) = opened.panel.borrow().clone().unwrap();
    vcx.update(|window, cx| hide(window, cx));
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("profile-panel").is_none());
    let wide = |cx: &App| models.read(cx).navigator.read(cx).members_open();
    assert!(vcx.update(|_, cx| wide(cx)));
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

/// A mention pressed by the keyboard opens the profile at its words, and one
/// pressed by the mouse at the pointer.
#[gpui::test]
fn a_mention_opens_the_profile_where_it_was_pressed(cx: &mut TestAppContext) {
    let (_, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let opened = watched(&mut vcx);
    let mut row = (*fixtures::messages_with(1, &["ask <@2>"])[0]).clone();
    row.key = owncord_client::types::MessageKey::Server(MessageId::new(900).unwrap());
    append(&models, &mut vcx, 70, Arc::new(row));
    let mouse = point(px(4.), px(4.));
    vcx.simulate_mouse_move(mouse, None, gpui::Modifiers::none());
    // The newest message, then what it has to press.
    row_keys::press(&mut vcx, "shift-tab");
    let found = (0..12).any(|_| {
        row_keys::press(&mut vcx, "tab enter");
        !opened.cards.borrow().is_empty()
    });
    assert!(found, "Tab reaches the mention");
    let (person, beside) = last(&opened).unwrap();
    assert_eq!(person, someone(2));
    assert!(!beside.contains(&mouse) && beside.size.width > px(0.));

    // Those are the words of the mention.
    let at = beside.center();
    vcx.simulate_click(at, gpui::Modifiers::none());
    vcx.run_until_parked();
    assert_eq!(last(&opened).unwrap().1.origin, at);
}
