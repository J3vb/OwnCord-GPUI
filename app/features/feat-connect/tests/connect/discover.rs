//! The Discover tab (UI-260): the public list, the picked server and the way
//! in.

use std::sync::Arc;

use feat_connect::Discovery;
use gpui::{KeyUpEvent, Keystroke, Modifiers};
use owncord_client::platform::server_key_of;
use owncord_client::server_list::{ListedServer, Region, Tag};

use super::*;

type Servers = Option<Arc<[ListedServer]>>;

/// The list as the tests give it, each answer after its time.
#[derive(Default)]
pub(super) struct List {
    answers: RefCell<VecDeque<(Duration, Servers)>>,
    loads: Cell<u32>,
    joined: RefCell<Vec<String>>,
    /// What the list says of a certificate.
    cert_listed: Option<bool>,
    /// The user turned the list off.
    pub(super) off: Cell<bool>,
    /// No more servers can be saved.
    pub(super) full: Cell<bool>,
}

impl Discovery for List {
    fn load(&self, cx: &mut App) -> Task<Servers> {
        self.loads.set(self.loads.get() + 1);
        let (wait, answer) = (self.answers.borrow_mut().pop_front()).expect("an answer");
        let timer = cx.background_executor().timer(wait);
        cx.background_executor().spawn(async move {
            timer.await;
            answer
        })
    }
    fn join(&self, server: &ListedServer) {
        self.joined.borrow_mut().push(server.host.clone());
    }
    fn listed(&self, _: &str, _: &str) -> Option<bool> {
        self.cert_listed
    }
}

fn listed(host: &str, name: &str) -> ListedServer {
    ListedServer {
        host: host.into(),
        key: server_key_of(host).unwrap(),
        name: name.into(),
        description: format!("All about {name}."),
        tags: vec![Tag::Gaming],
        languages: vec!["en".into()],
        region: Some(Region::Europe),
        needs_approval: false,
        cert_sha256: None,
        protocol_epoch: 0,
    }
}

const GAME: &str = "play.example:8443";
const BOOKS: &str = "books.example:8443";

fn two() -> Servers {
    let books = ListedServer {
        tags: vec![Tag::Books],
        languages: vec!["nl".into()],
        ..listed(BOOKS, "Boekenclub")
    };
    Some([listed(GAME, "Game Night"), books].into())
}

/// A screen whose list answers `answers`.
fn rig<const N: usize>(answers: [(u64, Servers); N]) -> (Rc<Fake>, Rc<List>) {
    let answers = answers.map(|(secs, list)| (Duration::from_secs(secs), list));
    let list = Rc::new(List {
        answers: RefCell::new(answers.into()),
        ..List::default()
    });
    let fake = Fake {
        list: Some(Rc::clone(&list)),
        ..Fake::default()
    };
    (Rc::new(fake), list)
}

fn there(vcx: &mut VisualTestContext, name: &'static str) -> bool {
    vcx.debug_bounds(name).is_some()
}

/// Opens the tab, picks Game Night and presses its button.
fn join_game(vcx: &mut VisualTestContext) {
    for name in [
        "servers-discover",
        "listed-play.example:8443",
        "listed-join",
    ] {
        click(vcx, name);
    }
}

/// Nothing is downloaded before the tab opens, and only the server that the
/// user picks is asked anything.
#[gpui::test]
fn the_list_comes_with_the_tab_and_only_the_picked_server_is_asked(cx: &mut TestAppContext) {
    let (fake, list) = rig([(1, two())]);
    let down = ServerHealth::Unreachable;
    fake.health.borrow_mut().insert(GAME.into(), down);
    fake.servers.borrow_mut().push(saved("home", "Home", "al"));
    let (view, _, mut vcx) = open(cx, Rc::clone(&fake));
    vcx.run_until_parked();
    fake.health_asked.borrow_mut().clear();
    assert_eq!(list.loads.get(), 0);
    assert!(there(&mut vcx, "server-home"));

    click(&mut vcx, "servers-discover");
    assert!(there(&mut vcx, "discover-said"), "it is loading");
    assert!(!there(&mut vcx, "discover-foot"));
    assert!(!there(&mut vcx, "server-home"));
    wait(&mut vcx, 2);
    assert!(there(&mut vcx, "listed-books.example:8443"));
    assert!(there(&mut vcx, "discover-foot"));
    assert!(there(&mut vcx, "listed-none"));
    assert!(fake.health_asked.borrow().is_empty());

    click(&mut vcx, "listed-play.example:8443");
    assert!(there(&mut vcx, "listed-details"));
    assert_eq!(*fake.health_asked.borrow(), [GAME]);
    let health = vcx.read_entity(&view, |v, _| v.listed_health().copied());
    assert_eq!(health, Some(ServerHealth::Unreachable));

    click(&mut vcx, "servers-mine");
    assert!(there(&mut vcx, "server-home"));
    assert!(!there(&mut vcx, "listed-details"));
}

/// An answer that comes after another server was picked belongs to the first
/// one, and shows when that is picked again.
#[gpui::test]
fn a_late_answer_stays_with_its_own_server(cx: &mut TestAppContext) {
    let (fake, _) = rig([(0, two())]);
    let down = ServerHealth::Unreachable;
    fake.health.borrow_mut().insert(GAME.into(), down);
    let after = [
        (GAME.into(), Duration::from_secs(1)),
        (BOOKS.into(), Duration::from_secs(3)),
    ];
    fake.health_after.borrow_mut().extend(after);
    let (view, _, mut vcx) = open(cx, Rc::clone(&fake));
    let health = |vcx: &mut VisualTestContext| {
        vcx.run_until_parked();
        vcx.read_entity(&view, |v, _| v.listed_health().copied())
    };
    click(&mut vcx, "servers-discover");
    click(&mut vcx, "listed-play.example:8443");
    click(&mut vcx, "listed-books.example:8443");
    wait(&mut vcx, 2);
    assert_eq!(health(&mut vcx), None, "still asking");
    wait(&mut vcx, 2);
    assert_eq!(health(&mut vcx), Some(ServerHealth::Untrusted));
    click(&mut vcx, "listed-play.example:8443");
    assert_eq!(health(&mut vcx), Some(down));
}

/// The server is saved and its register form opens; the list hears of it for
/// the certificate question.
#[gpui::test]
fn joining_saves_the_server_and_opens_its_register_form(cx: &mut TestAppContext) {
    let (fake, list) = rig([(0, two())]);
    fake.registrations.set(takes(RegistrationMode::Open));
    let (view, _, mut vcx) = open(cx, Rc::clone(&fake));
    join_game(&mut vcx);
    assert_eq!(*list.joined.borrow(), [GAME]);
    let saved: Vec<_> = (fake.servers.borrow().iter())
        .map(|s| (s.key.clone(), s.name.clone()))
        .collect();
    assert_eq!(saved, [(GAME.to_owned(), "Game Night".to_owned())]);
    assert!(dialog_open(&view, &mut vcx));
    assert!(!vcx.read_entity(&view, |v, _| v.browsing()));
}

/// A server that is saved already is not saved twice: its form opens.
#[gpui::test]
fn a_saved_server_is_signed_in_to(cx: &mut TestAppContext) {
    let (fake, list) = rig([(0, two())]);
    fake.servers.borrow_mut().push(saved(GAME, "Mine", "al"));
    let (view, _, mut vcx) = open(cx, Rc::clone(&fake));
    join_game(&mut vcx);
    assert_eq!(*list.joined.borrow(), [GAME]);
    assert_eq!(fake.servers.borrow().len(), 1);
    assert!(!dialog_open(&view, &mut vcx));
    let values = vcx.read_entity(&view, |v, cx| v.form_values(cx));
    assert_eq!(values.1.as_ref(), "al");
}

/// With no room for another saved server the address still goes to the form,
/// without the name and the password typed for the server before it.
#[gpui::test]
fn joining_with_a_full_list_keeps_no_login_of_another_server(cx: &mut TestAppContext) {
    let (fake, list) = rig([(0, two())]);
    list.full.set(true);
    let (view, _, mut vcx) = open(cx, Rc::clone(&fake));
    vcx.update(|w, cx| {
        view.update(cx, |v, cx| {
            v.fill_form_for_test(["home", "al", "secret"], w, cx);
        });
    });
    join_game(&mut vcx);
    let (host, username) = vcx.read_entity(&view, |v, cx| v.form_values(cx));
    assert_eq!((host.as_ref(), username.as_ref()), (GAME, ""));
    let error = vcx.read_entity(&view, |v, _| v.flow().error());
    assert!(error.is_some());
    // Without a password the form is not sent.
    vcx.simulate_input("al");
    vcx.update(|w, cx| view.update(cx, |v, cx| v.submit(w, cx)));
    vcx.run_until_parked();
    assert_eq!(*fake.calls.borrow(), [""; 0]);
}

/// Joining, backing out and opening the tab again still shows what the picked
/// server answered.
#[gpui::test]
fn the_answer_of_the_picked_server_stays_after_joining(cx: &mut TestAppContext) {
    let (fake, _) = rig([(0, two()), (0, two())]);
    fake.registrations.set(takes(RegistrationMode::Open));
    let (view, _, mut vcx) = open(cx, Rc::clone(&fake));
    join_game(&mut vcx);
    assert!(dialog_open(&view, &mut vcx));
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    click(&mut vcx, "servers-discover");
    let health = vcx.read_entity(&view, |v, _| v.listed_health().copied());
    assert_eq!(health, Some(ServerHealth::Untrusted));
}

/// A list that does not come says so and can be asked for again. Leaving the
/// tab and coming back while it loads asks once.
#[gpui::test]
fn a_list_that_fails_is_tried_again(cx: &mut TestAppContext) {
    let (fake, list) = rig([(1, None), (1, two()), (0, None)]);
    let (_, _, mut vcx) = open(cx, fake);
    click(&mut vcx, "servers-discover");
    assert!(!there(&mut vcx, "discover-retry"));
    wait(&mut vcx, 2);
    click(&mut vcx, "discover-retry");
    click(&mut vcx, "servers-mine");
    click(&mut vcx, "servers-discover");
    assert_eq!(list.loads.get(), 2, "the download goes on");
    wait(&mut vcx, 2);
    assert!(there(&mut vcx, "listed-play.example:8443"));

    click(&mut vcx, "servers-mine");
    click(&mut vcx, "servers-discover");
    assert_eq!(list.loads.get(), 3);
    assert!(there(&mut vcx, "discover-retry"));
}

/// The words in the field narrow the list; a server that they hide is not
/// picked any more.
#[gpui::test]
fn the_search_hides_servers_and_lets_the_picked_one_go(cx: &mut TestAppContext) {
    let (fake, _) = rig([(0, two())]);
    let (_, _, mut vcx) = open(cx, fake);
    click(&mut vcx, "servers-discover");
    click(&mut vcx, "listed-play.example:8443");
    click(&mut vcx, "discover-search");
    vcx.simulate_input("boek");
    vcx.run_until_parked();
    assert!(!there(&mut vcx, "listed-play.example:8443"));
    assert!(there(&mut vcx, "listed-books.example:8443"));
    assert!(there(&mut vcx, "listed-none"));
    vcx.simulate_input("x");
    vcx.run_until_parked();
    assert!(there(&mut vcx, "discover-said"));
}

/// The arrow keys walk the tabs and the cards; Enter picks a server.
#[gpui::test]
fn the_keyboard_reaches_every_card(cx: &mut TestAppContext) {
    let (fake, _) = rig([(0, two()), (0, two())]);
    fake.servers.borrow_mut().push(saved("home", "Home", "al"));
    let (_, _, mut vcx) = open(cx, Rc::clone(&fake));
    click(&mut vcx, "servers-discover");
    vcx.simulate_keystrokes("left");
    vcx.run_until_parked();
    assert!(there(&mut vcx, "server-home"));
    vcx.simulate_keystrokes("right");
    vcx.run_until_parked();
    // The field, the three filters and then the cards.
    vcx.simulate_keystrokes("tab tab tab tab tab");
    vcx.simulate_keystrokes("down enter");
    let keystroke = Keystroke::parse("enter").unwrap();
    vcx.simulate_event(KeyUpEvent { keystroke });
    vcx.run_until_parked();
    assert_eq!(fake.health_asked.borrow().last().unwrap(), BOOKS);
}

/// A list that is turned off is closed: turned on again, the saved servers
/// show.
#[gpui::test]
fn a_list_turned_off_and_on_again_starts_closed(cx: &mut TestAppContext) {
    let (fake, list) = rig([(0, two())]);
    let (view, models, mut vcx) = open(cx, fake);
    click(&mut vcx, "servers-discover");
    for off in [true, false] {
        list.off.set(off);
        let navigator = vcx.read_entity(&models, |m, _| m.navigator.clone());
        vcx.update(|_, cx| navigator.update(cx, |_, cx| cx.notify()));
        vcx.run_until_parked();
        assert_eq!(there(&mut vcx, "servers-discover"), !off);
    }
    assert!(!vcx.read_entity(&view, |v, _| v.browsing()));
}

/// Without the list there are no tabs.
#[gpui::test]
fn the_setting_takes_the_tab_away(cx: &mut TestAppContext) {
    let (_, _, mut vcx) = open(cx, Rc::new(Fake::default()));
    assert!(there(&mut vcx, "server-panel"));
    assert!(!there(&mut vcx, "servers-discover"));
}

/// On the narrow page the cards and the picked server stand below each other.
#[gpui::test]
fn the_narrow_page_has_the_list_too(cx: &mut TestAppContext) {
    let (fake, list) = rig([(0, two())]);
    let (_, _, mut vcx) = open(cx, Rc::clone(&fake));
    vcx.simulate_resize(size(px(620.), px(900.)));
    vcx.run_until_parked();
    click(&mut vcx, "servers-discover");
    click(&mut vcx, "listed-books.example:8443");
    let card = vcx.debug_bounds("listed-books.example:8443").unwrap();
    let details = vcx.debug_bounds("listed-details").unwrap();
    assert!(details.top() > card.bottom() || card.top() < px(0.));
    let join = vcx.debug_bounds("listed-join").unwrap().center();
    vcx.simulate_click(join, Modifiers::none());
    vcx.run_until_parked();
    assert_eq!(*list.joined.borrow(), [BOOKS]);
}

/// The certificate question says whether the list knows the certificate, and
/// still asks.
#[gpui::test]
fn the_certificate_question_says_what_the_list_knows(cx: &mut TestAppContext) {
    for says in [Some(true), Some(false), None] {
        let fake = Rc::into_inner(untrusted("h")).unwrap();
        let list = List {
            cert_listed: says,
            ..List::default()
        };
        let fake = Fake {
            list: Some(Rc::new(list)),
            ..fake
        };
        let (view, _, mut vcx) = open(cx, Rc::new(fake));
        vcx.update(|w, cx| {
            view.update(cx, |v, cx| {
                v.fill_form_for_test(["h", "u", "p"], w, cx);
                v.address_left(w, cx);
            });
        });
        vcx.run_until_parked();
        assert!(matches!(stage(&view, &mut vcx), Stage::Certificate(_)));
        assert_eq!(there(&mut vcx, "cert-listed"), says.is_some());
    }
}

/// A certificate question never opens over the public servers, and is not
/// lost either: it waits for the form.
#[gpui::test]
fn the_certificate_question_waits_for_the_form(cx: &mut TestAppContext) {
    let fake = Rc::into_inner(untrusted("h")).unwrap();
    let (_, list) = rig([(0, two())]);
    let fake = Fake {
        list: Some(list),
        ..fake
    };
    let (view, _, mut vcx) = open(cx, Rc::new(fake));
    vcx.update(|window, _| window.activate_window());
    vcx.simulate_input("h");
    vcx.simulate_keystrokes("tab");
    vcx.run_until_parked();
    click(&mut vcx, "servers-discover");
    wait(&mut vcx, 1);
    assert_eq!(stage(&view, &mut vcx), Stage::Form);
    click(&mut vcx, "servers-mine");
    wait(&mut vcx, 1);
    assert!(matches!(stage(&view, &mut vcx), Stage::Certificate(_)));
}

/// The form stays until the server took the connection: the other tab does
/// not open over a sign-in that is through.
#[gpui::test]
fn the_tab_stays_shut_while_the_server_is_awaited(cx: &mut TestAppContext) {
    let (fake, list) = rig([(0, two())]);
    fake.replies.borrow_mut().push_back(Ok(connected()));
    let (view, _, mut vcx) = open(cx, fake);
    sign_in_by_keyboard(&mut vcx);
    vcx.run_until_parked();
    assert_eq!(vcx.read_entity(&view, |v, _| v.greets()), Some(false));
    click(&mut vcx, "servers-discover");
    assert!(!vcx.read_entity(&view, |v, _| v.browsing()));
    assert_eq!(list.loads.get(), 0);
}
