//! The profile card and a person's menu: what they show, what they ask of
//! the client, and how the note keeps what was typed.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use feat_profiles::{ProfileActions, Profiles};
use gpui::{
    App, AppContext as _, Bounds, Context, Entity, IntoElement, Modifiers, ParentElement as _,
    Pixels, Render, Styled as _, Task, TestAppContext, VisualTestContext, Window, div, point, px,
    size,
};
use owncord_client::PrivacyError;
use owncord_client::types::{
    AttemptId, ChannelId, ConnectionState, DeltaGroup, DeltaKind, GameActivity, ListeningActivity,
    MemberRow, PresenceRow, Rev, RoleId, RoleRow, SessionId, UserId, UserStatus,
};
use owncord_services::{
    HidePanel, PeopleChat, Person, open_profile, person_menu, profile_panel, set_people_chat,
};
use owncord_ui::{Key, MenuItem, OverlayHost, Text};
use owncord_viewmodel::{ViewModels, fixtures, now_unix_ms};

const READ_TAKES: Duration = Duration::from_millis(200);
const SAVE_PAUSE: Duration = Duration::from_secs(1);

#[derive(Debug, Clone, PartialEq)]
enum Asked {
    Note(Person, String),
    Blocked(Person, bool),
    Message(Person),
    Call(Person),
    Warn(Person),
    Role(Person),
    Report(Person),
    Mute(Person),
    Main,
}

struct Fake {
    stored: RefCell<Result<String, PrivacyError>>,
    refuse: Cell<bool>,
    developer: Cell<bool>,
    moderator: Cell<bool>,
    asked: RefCell<Vec<Asked>>,
}

impl Default for Fake {
    fn default() -> Self {
        Self {
            stored: RefCell::new(Ok(String::new())),
            refuse: Cell::new(false),
            developer: Cell::new(false),
            moderator: Cell::new(false),
            asked: RefCell::default(),
        }
    }
}

struct Actions(Rc<Fake>);

impl Actions {
    /// One entry that says what it was asked, for a moderator.
    fn entry(&self, label: Key, says: Asked) -> Vec<MenuItem> {
        let fake = Rc::clone(&self.0);
        let entry = MenuItem::new(Text::new(label), move |_, _| {
            fake.asked.borrow_mut().push(says.clone());
        });
        (self.0.moderator.get())
            .then_some(entry)
            .into_iter()
            .collect()
    }

    fn answer<T: 'static>(&self, ok: T) -> Task<Result<T, PrivacyError>> {
        Task::ready(if self.0.refuse.get() {
            Err(PrivacyError::RateLimited)
        } else {
            Ok(ok)
        })
    }
}

impl ProfileActions for Actions {
    fn note(&self, _: Person, cx: &mut App) -> Task<Result<String, PrivacyError>> {
        let stored = match &*self.0.stored.borrow() {
            Ok(text) => Ok(text.clone()),
            Err(_) => Err(PrivacyError::RateLimited),
        };
        let executor = cx.background_executor().clone();
        cx.background_executor().spawn(async move {
            executor.timer(READ_TAKES).await;
            stored
        })
    }
    fn set_note(
        &self,
        person: Person,
        text: String,
        _: &mut App,
    ) -> Task<Result<String, PrivacyError>> {
        (self.0.asked.borrow_mut()).push(Asked::Note(person, text.clone()));
        self.answer(text)
    }
    fn set_blocked(
        &self,
        person: Person,
        blocked: bool,
        _: &mut App,
    ) -> Task<Result<(), PrivacyError>> {
        (self.0.asked.borrow_mut()).push(Asked::Blocked(person, blocked));
        self.answer(())
    }
    fn message(&self, person: Person, _: &mut App) {
        self.0.asked.borrow_mut().push(Asked::Message(person));
    }
    fn call(&self, person: Person, _: &mut App) {
        self.0.asked.borrow_mut().push(Asked::Call(person));
    }
    fn moderate(&self, person: Person, _: &Entity<OverlayHost>, _: &App) -> Vec<MenuItem> {
        self.entry(Key::ModWarn, Asked::Warn(person))
    }
    fn report(&self, person: Person, _: &Entity<OverlayHost>, _: &mut Window, _: &mut App) {
        self.0.asked.borrow_mut().push(Asked::Report(person));
    }
    fn roles(&self, person: Person, _: &App) -> Vec<(RoleId, bool, MenuItem)> {
        let role = RoleId::new(4).unwrap();
        let entries = self.entry(Key::ModBan, Asked::Role(person));
        entries
            .into_iter()
            .map(|item| (role, false, item))
            .collect()
    }
    fn developer_mode(&self) -> bool {
        self.0.developer.get()
    }
    fn show_main_window(&self, _: &mut App) {
        self.0.asked.borrow_mut().push(Asked::Main);
    }
}

/// A chat where the user moderates everybody's voice channel.
struct VoiceChat(Rc<Fake>);

impl PeopleChat for VoiceChat {
    fn can_mention(&self, _: Person, _: &App) -> bool {
        true
    }
    fn mention(&self, _: Person, _: &mut Window, _: &mut App) {}
    fn join_room(&self, _: ChannelId, _: &mut App) {}
    fn voice_items(&self, person: Person, _: &App) -> Vec<MenuItem> {
        let fake = Rc::clone(&self.0);
        vec![MenuItem::new(Text::new(Key::ModeratorMute), move |_, _| {
            fake.asked.borrow_mut().push(Asked::Mute(person));
        })]
    }
}

/// A window with nothing but the profiles over it, and a panel at its left.
struct Page {
    profiles: Entity<Profiles>,
    panel: Option<(Person, HidePanel)>,
}

impl Render for Page {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let panel = (self.panel.clone()).and_then(|(p, hide)| profile_panel(p, hide, window, cx));
        div()
            .size_full()
            .children(panel.map(|p| div().w(px(340.)).h_full().child(p)))
            .child(self.profiles.clone())
    }
}

struct Bench {
    profiles: Entity<Profiles>,
    page: Entity<Page>,
    models: Entity<ViewModels>,
    fake: Rc<Fake>,
    vcx: VisualTestContext,
}

fn session() -> SessionId {
    SessionId::new(3).unwrap()
}

fn person(n: i64) -> Person {
    Person {
        session: session(),
        user: UserId::new(n).unwrap(),
    }
}

impl Bench {
    /// The sample's five people, the viewer is owl (user 1).
    fn new(cx: &mut TestAppContext) -> Self {
        owncord_ui::testing::init(cx);
        let fake = Rc::new(Fake::default());
        let actions = Rc::new(Actions(Rc::clone(&fake)));
        let (models, profiles) = cx.update(|cx| {
            let m = fixtures::models(cx);
            fixtures::load(&m, session(), 2, cx);
            let p = feat_profiles::init(m.clone(), actions, cx);
            (m, p)
        });
        let p = profiles.clone();
        let (page, _, vcx) =
            owncord_ui::testing::open_window(cx, size(px(1000.), px(800.)), |_, cx| {
                cx.new(|_| Page {
                    profiles: p,
                    panel: None,
                })
            });
        Self {
            profiles,
            page,
            models,
            fake,
            vcx,
        }
    }

    fn open(&mut self, n: i64) {
        self.vcx.update(|window, cx| {
            let row = Bounds::new(point(px(760.), px(200.)), size(px(220.), px(40.)));
            open_profile(person(n), row, window, cx);
        });
        self.vcx.run_until_parked();
    }

    /// Shows the panel of user `n` and counts how often it is hidden.
    fn dock(&mut self, n: i64) -> Rc<Cell<u32>> {
        let hidden = Rc::new(Cell::new(0));
        let count = Rc::clone(&hidden);
        let hide: HidePanel = Rc::new(move |_, _| count.set(count.get() + 1));
        self.set_panel(Some((person(n), hide)));
        hidden
    }

    fn set_panel(&mut self, panel: Option<(Person, HidePanel)>) {
        self.page.update(&mut self.vcx, |p, cx| {
            p.panel = panel;
            cx.notify();
        });
        self.vcx.run_until_parked();
    }

    fn docked_note(&mut self) -> owncord_ui::ComposerEditor {
        self.vcx.update(|_, cx| {
            let panel = self.profiles.read(cx).docked().unwrap().read(cx);
            panel.note().unwrap().read(cx).editor().clone()
        })
    }

    fn wait(&mut self, time: Duration) {
        self.vcx.executor().advance_clock(time);
        self.vcx.run_until_parked();
    }

    fn shown(&self) -> Option<Person> {
        self.vcx.read_entity(&self.profiles, |p, _| p.shown())
    }

    fn note(&mut self) -> owncord_ui::ComposerEditor {
        self.vcx.update(|_, cx| {
            let card = self.profiles.read(cx).card().unwrap().read(cx);
            card.note().unwrap().read(cx).editor().clone()
        })
    }

    fn type_note(&mut self, text: &str) {
        let editor = self.note();
        self.vcx.update(|w, cx| editor.focus(w, cx));
        self.vcx.simulate_input(text);
        self.vcx.run_until_parked();
    }

    fn note_text(&mut self) -> String {
        let editor = self.note();
        self.vcx.update(|_, cx| editor.value(cx).to_string())
    }

    fn drawn(&mut self, name: &'static str) -> bool {
        self.vcx.debug_bounds(name).is_some()
    }

    fn at(&mut self, name: &'static str) -> Bounds<Pixels> {
        (self.vcx.debug_bounds(name)).unwrap_or_else(|| panic!("{name} was not drawn"))
    }

    fn click(&mut self, name: &'static str) {
        let at = self.at(name).center();
        self.vcx.simulate_click(at, Modifiers::none());
        self.vcx.run_until_parked();
    }

    fn apply(&mut self, kinds: Vec<DeltaKind>) {
        self.vcx.update(|_, cx| {
            self.models.update(cx, |m, cx| {
                m.apply_group(DeltaGroup::new(session(), Rev(200), kinds), cx);
            });
        });
        self.vcx.run_until_parked();
    }

    /// Makes user 2 the only member besides the viewer, as `row`.
    fn member(&mut self, row: MemberRow, presence: PresenceRow) {
        let me = MemberRow::new(person(1).user, "owl");
        let members = [
            (Arc::new(me), Arc::new(PresenceRow::new(UserStatus::Online))),
            (Arc::new(row), Arc::new(presence)),
        ];
        self.apply(vec![DeltaKind::MembersSnapshot {
            members: members.to_vec().into(),
        }]);
    }

    fn connected(&mut self, up: bool) {
        let state = if up {
            ConnectionState::Connected {
                attempt: AttemptId(2),
                restart_at: None,
            }
        } else {
            ConnectionState::ServerBusy
        };
        self.vcx.update(|_, cx| {
            let servers = self.models.read(cx).servers.clone();
            servers.update(cx, |s, cx| {
                s.set_state(session(), &state);
                cx.notify();
            });
        });
        self.vcx.run_until_parked();
    }

    fn menu(&mut self, n: i64) -> Vec<String> {
        self.vcx.update(|_, cx| {
            (person_menu(person(n), cx).iter())
                .filter(|i| !i.is_separator())
                .map(|i| i.label().to_owned())
                .collect()
        })
    }

    /// Opens the menu of the button `name` and clicks its first entry.
    fn pick(&mut self, name: &'static str) {
        self.click(name);
        let at = self.at(name);
        let entry = point(at.left() + px(20.), at.bottom() + px(22.));
        self.vcx.simulate_click(entry, Modifiers::none());
        self.vcx.run_until_parked();
    }

    fn asked(&self) -> Vec<Asked> {
        self.fake.asked.borrow().clone()
    }
}

/// UI-83: what is known about someone has its row, what is not has none.
#[gpui::test]
fn the_card_shows_what_is_known(cx: &mut TestAppContext) {
    let mut b = Bench::new(cx);
    b.open(2);
    assert_eq!(b.shown(), Some(person(2)));
    for row in ["profile-voice", "profile-playing", "profile-note"] {
        assert!(b.drawn(row), "{row}");
    }
    for row in ["profile-about", "profile-custom-status", "profile-role"] {
        assert!(!b.drawn(row), "{row}");
    }

    let role = Arc::new(RoleRow::new(RoleId::new(4).unwrap(), "Moderator", 1));
    b.apply(vec![DeltaKind::RolesChanged {
        roles: Arc::from([role]),
    }]);
    let mut row = MemberRow::new(person(2).user, "ann");
    row.about = Some("Likes maps".into());
    row.created_at = Some("2026-01-02T10:00:00Z".into());
    row.role_ids = Arc::from([RoleId::new(4).unwrap()]);
    let mut presence = PresenceRow::new(UserStatus::Idle);
    presence.custom_status = Some("back at eight".into());
    b.member(row, presence);
    for row in [
        "profile-about",
        "profile-custom-status",
        "profile-role",
        "profile-joined",
    ] {
        assert!(b.drawn(row), "{row}");
    }
}

/// The card stands beside what was pressed and never over it.
#[gpui::test]
fn the_card_stands_beside_the_row(cx: &mut TestAppContext) {
    let mut b = Bench::new(cx);
    b.open(2);
    let card = b.at("profile-card");
    assert!(card.right() <= px(750.), "{card:?}");
    assert!(card.top() >= px(8.) && card.bottom() <= px(792.));
}

/// Escape, a press beside it, and leaving the server close the card.
#[gpui::test]
fn the_card_closes(cx: &mut TestAppContext) {
    let mut b = Bench::new(cx);
    b.open(2);
    b.vcx.simulate_keystrokes("escape");
    assert_eq!(b.shown(), None, "Escape");

    // More often than the card has buttons: Tab stays inside.
    b.open(2);
    b.vcx.simulate_keystrokes(&"tab ".repeat(12));
    b.vcx.simulate_keystrokes("escape");
    assert_eq!(b.shown(), None, "Escape after Tab");

    b.open(2);
    b.vcx
        .simulate_click(point(px(20.), px(700.)), Modifiers::none());
    b.vcx.run_until_parked();
    assert_eq!(b.shown(), None, "a press beside it");

    // The person leaves the server while their card is open.
    b.open(2);
    b.apply(vec![DeltaKind::MemberRemoved {
        user: person(2).user,
    }]);
    assert_eq!(b.shown(), None, "they left");
    b.open(2);
    assert_eq!(b.shown(), None, "nobody to show");
}

/// The viewer's own card has no note and no row of actions.
#[gpui::test]
fn the_own_card_has_no_actions(cx: &mut TestAppContext) {
    let mut b = Bench::new(cx);
    b.open(1);
    assert!(b.drawn("profile-card"));
    for part in [
        "profile-note",
        "profile-message",
        "profile-call",
        "profile-mention",
        "profile-report",
        "profile-block",
    ] {
        assert!(!b.drawn(part), "{part}");
    }
}

/// Report closes the card and asks about that person.
#[gpui::test]
fn report_is_on_the_card(cx: &mut TestAppContext) {
    let mut b = Bench::new(cx);
    b.open(2);
    b.click("profile-report");
    assert_eq!(b.asked(), [Asked::Report(person(2))]);
    assert_eq!(b.shown(), None);
}

/// A song stands on the card with its progress.
#[gpui::test]
fn a_song_shows_how_far_it_is(cx: &mut TestAppContext) {
    let mut b = Bench::new(cx);
    b.open(2);
    assert!(!b.drawn("profile-song"));
    b.vcx.simulate_keystrokes("escape");
    let mut listening = PresenceRow::new(UserStatus::Online);
    listening.listening = ListeningActivity::new("Song", "Band", "Player", now_unix_ms(), 60_000);
    b.member(MemberRow::new(person(2).user, "birb"), listening);
    b.open(2);
    assert!(b.drawn("profile-song") && b.drawn("progress-line"));
}

/// Message and Call go to the person of the card, and close it.
#[gpui::test]
fn message_and_call(cx: &mut TestAppContext) {
    let mut b = Bench::new(cx);
    b.open(2);
    b.click("profile-message");
    assert_eq!(b.shown(), None);
    b.open(3);
    b.click("profile-call");
    assert_eq!(
        b.asked(),
        [Asked::Message(person(2)), Asked::Call(person(3))]
    );

    // Blocked: neither, until they are unblocked.
    let blocked = b.models.clone();
    b.vcx
        .update(|_, cx| fixtures::set_blocks(&blocked, session(), vec![person(2).user], cx));
    b.open(2);
    b.click("profile-message");
    b.click("profile-call");
    assert_eq!(b.asked().len(), 2);
    assert_eq!(b.shown(), Some(person(2)));
}

/// A question left open when the main window went does not come back in the
/// next one, where it could not close.
#[gpui::test]
fn a_new_window_starts_without_a_question(cx: &mut TestAppContext) {
    let mut b = Bench::new(cx);
    b.open(2);
    b.click("profile-block");
    assert!(b.drawn("block-person-confirm"));
    b.vcx.update(|window, _| window.remove_window());
    let p = b.profiles.clone();
    let (_, _, mut vcx) =
        owncord_ui::testing::open_window(&mut b.vcx, size(px(1000.), px(800.)), |_, cx| {
            cx.new(|_| Page {
                profiles: p,
                panel: None,
            })
        });
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("block-person-confirm").is_none());
}

/// Blocking asks first; unblocking does not.
#[gpui::test]
fn blocking_asks_first(cx: &mut TestAppContext) {
    let mut b = Bench::new(cx);
    b.open(2);
    b.click("profile-block");
    assert_eq!(b.shown(), None);
    assert_eq!(b.asked(), [], "not before the answer");
    // The question lies in the middle of the window, not at the card's place.
    let yes = b.at("block-person-confirm").center().y;
    assert!(yes > px(400.) && yes < px(550.), "{yes:?}");
    b.click("block-person-confirm");
    assert_eq!(b.asked(), [Asked::Blocked(person(2), true)]);

    let models = b.models.clone();
    b.vcx
        .update(|_, cx| fixtures::set_blocks(&models, session(), vec![person(2).user], cx));
    b.open(2);
    b.click("profile-block");
    assert_eq!(b.asked().last(), Some(&Asked::Blocked(person(2), false)));
}

/// The stored note cannot be typed over before it has arrived, and what is
/// typed then is saved once, after a pause.
#[gpui::test]
fn a_note_is_read_before_it_can_change(cx: &mut TestAppContext) {
    let mut b = Bench::new(cx);
    *b.fake.stored.borrow_mut() = Ok("met in Ghent".into());
    b.open(2);
    b.type_note("x");
    assert_eq!(b.note_text(), "", "not while it loads");
    b.wait(READ_TAKES);
    assert_eq!(b.note_text(), "met in Ghent");
    b.wait(SAVE_PAUSE);
    assert_eq!(b.asked(), [], "reading saves nothing");

    b.type_note(" in May");
    assert_eq!(b.asked(), [], "not at every key");
    b.wait(SAVE_PAUSE);
    assert_eq!(
        b.asked(),
        [Asked::Note(person(2), "met in Ghent in May".into())]
    );
}

/// A note that could not be read stays as the server has it.
#[gpui::test]
fn a_note_that_did_not_load_stays(cx: &mut TestAppContext) {
    let mut b = Bench::new(cx);
    *b.fake.stored.borrow_mut() = Err(PrivacyError::RateLimited);
    b.open(2);
    b.wait(READ_TAKES);
    assert!(b.drawn("profile-note-problem"));
    b.type_note("new");
    b.wait(SAVE_PAUSE);
    b.vcx.simulate_keystrokes("escape");
    b.vcx.run_until_parked();
    assert_eq!(b.asked(), []);
}

/// Closing the card within the pause still saves what was typed.
#[gpui::test]
fn closing_saves_the_note(cx: &mut TestAppContext) {
    let mut b = Bench::new(cx);
    b.open(2);
    b.wait(READ_TAKES);
    b.type_note("plays chess");
    b.vcx.simulate_keystrokes("escape");
    b.vcx.run_until_parked();
    assert_eq!(b.shown(), None);
    assert_eq!(b.asked(), [Asked::Note(person(2), "plays chess".into())]);
    b.wait(SAVE_PAUSE);
    assert_eq!(b.asked().len(), 1, "once");
}

/// A refused save says so and goes out again with the next change.
#[gpui::test]
fn a_refused_note_is_told(cx: &mut TestAppContext) {
    let mut b = Bench::new(cx);
    b.open(2);
    b.wait(READ_TAKES);
    b.fake.refuse.set(true);
    b.type_note("a");
    b.wait(SAVE_PAUSE);
    assert!(b.drawn("profile-note-problem"));
    assert_eq!(b.note_text(), "a", "the text stays");
    b.fake.refuse.set(false);
    b.type_note("b");
    b.wait(SAVE_PAUSE);
    assert!(!b.drawn("profile-note-problem"));
    assert_eq!(b.asked().last(), Some(&Asked::Note(person(2), "ab".into())));
}

/// Edge case: the connection was away while the note was read, or saved. It
/// is tried again once the server is back, and by hand with Retry.
#[gpui::test]
fn a_note_is_tried_again_when_the_server_is_back(cx: &mut TestAppContext) {
    let mut b = Bench::new(cx);
    b.connected(false);
    *b.fake.stored.borrow_mut() = Err(PrivacyError::RateLimited);
    b.dock(2);
    b.wait(READ_TAKES);
    assert!(b.drawn("profile-note-retry"));
    *b.fake.stored.borrow_mut() = Ok("met in Ghent".into());
    b.connected(true);
    b.wait(READ_TAKES);
    let note = b.docked_note();
    let text = |b: &mut Bench| b.vcx.update(|_, cx| note.value(cx).to_string());
    assert_eq!(text(&mut b), "met in Ghent");

    b.connected(false);
    b.fake.refuse.set(true);
    b.vcx.update(|w, cx| note.focus(w, cx));
    b.vcx.simulate_input("!");
    b.wait(SAVE_PAUSE);
    b.click("profile-note-retry");
    assert_eq!(b.asked().len(), 2, "by hand");
    assert!(b.drawn("profile-note-problem"));
    b.fake.refuse.set(false);
    b.connected(true);
    assert_eq!(b.asked().len(), 3);
    assert!(!b.drawn("profile-note-problem"));
    b.connected(false);
    b.connected(true);
    assert_eq!(b.asked().len(), 3, "nothing is left to save");
}

/// Edge case: the note can't be saved any more when the card closes.
#[gpui::test]
fn a_note_lost_at_closing_is_told(cx: &mut TestAppContext) {
    let mut b = Bench::new(cx);
    b.open(2);
    b.wait(READ_TAKES);
    b.type_note("plays chess");
    b.fake.refuse.set(true);
    b.vcx.simulate_keystrokes("escape");
    b.vcx.run_until_parked();
    let told = b.vcx.update(|_, cx| owncord_ui::toast::shown(cx));
    assert_eq!(told.len(), 1);
    assert!(
        told[0]
            .message
            .starts_with("Couldn't save your note about ")
    );
}

/// "for 23 min" goes on while the card stands there.
#[gpui::test]
fn the_time_in_a_game_moves_on(cx: &mut TestAppContext) {
    let mut b = Bench::new(cx);
    let drawn = |b: &mut Bench| {
        b.open(2);
        let card = b
            .vcx
            .update(|_, cx| b.profiles.read(cx).card().unwrap().clone());
        let times = Rc::new(Cell::new(0));
        let count = Rc::clone(&times);
        let sub = b
            .vcx
            .update(|_, cx| cx.observe(&card, move |_, _| count.set(count.get() + 1)));
        b.wait(Duration::from_secs(61));
        drop(sub);
        b.vcx.simulate_keystrokes("escape");
        times.get()
    };
    assert_eq!(drawn(&mut b), 0, "nothing to count");
    let mut playing = PresenceRow::new(UserStatus::Online);
    playing.activity = GameActivity::new("Chess", 0);
    b.member(MemberRow::new(person(2).user, "birb"), playing);
    assert_eq!(drawn(&mut b), 1);
}

/// The menu names what fits the person: talking to others, editing oneself,
/// and the id only for developers.
#[gpui::test]
fn the_menu_fits_the_person(cx: &mut TestAppContext) {
    let mut b = Bench::new(cx);
    let other = b.menu(2);
    for label in ["Profile", "Mention", "Message", "Call", "Block"] {
        assert!(other.iter().any(|l| l == label), "{label} in {other:?}");
    }
    let own = b.menu(1);
    assert!(own.iter().any(|l| l == "Mention"), "{own:?}");
    assert!(!own.iter().any(|l| l == "Block" || l == "Message"));
    assert!(!other.iter().any(|l| l.contains("ID")));
    b.fake.developer.set(true);
    assert!(b.menu(2).iter().any(|l| l.contains("ID")));
    b.vcx.update(|window, cx| {
        let menu = person_menu(person(2), cx);
        let copy = menu.iter().find(|i| i.label() == "Copy User ID").unwrap();
        copy.activate(window, cx);
        let copied = cx.read_from_clipboard().and_then(|c| c.text());
        assert_eq!(copied.as_deref(), Some("2"));
        assert_eq!(owncord_ui::toast::shown(cx)[0].message, "User ID copied");
    });
    assert_eq!(b.menu(99), Vec::<String>::new());
}

/// What a moderator may do is in the menu. Roles are given on the card,
/// which stays for it.
#[gpui::test]
fn a_moderator_acts_from_the_menu_and_the_card(cx: &mut TestAppContext) {
    let mut b = Bench::new(cx);
    b.open(2);
    assert!(!b.drawn("profile-role-add"));
    assert!(!b.menu(2).iter().any(|l| l == "Warn"));
    b.fake.moderator.set(true);
    let menu = b.menu(2);
    assert!(menu.iter().any(|l| l == "Warn"), "{menu:?}");
    assert!(!b.menu(1).iter().any(|l| l == "Warn"), "not oneself");

    b.vcx.simulate_keystrokes("escape");
    b.open(2);
    let (add, card) = (b.at("profile-role-add"), b.at("profile-card"));
    assert!(add.right() < card.right(), "{add:?} in {card:?}");
    b.pick("profile-role-add");
    assert_eq!(b.asked(), [Asked::Role(person(2))]);
    assert_eq!(b.shown(), Some(person(2)));
}

/// The acts in a voice channel are a group of their own in the menu, also
/// for somebody with no other right.
#[gpui::test]
fn a_person_in_voice_is_moderated_there_too(cx: &mut TestAppContext) {
    let mut b = Bench::new(cx);
    let chat = Rc::new(VoiceChat(Rc::clone(&b.fake)));
    b.vcx.update(|_, cx| set_people_chat(chat, cx));
    b.vcx.update(|window, cx| {
        let menu = person_menu(person(2), cx);
        let mute = menu.iter().find(|i| i.label() == "Server mute").unwrap();
        mute.activate(window, cx);
    });
    assert_eq!(b.asked(), [Asked::Mute(person(2))]);

    b.fake.moderator.set(true);
    b.vcx.update(|_, cx| {
        let menu = person_menu(person(2), cx);
        let at = menu.iter().position(|i| i.label() == "Server mute");
        let at = at.unwrap();
        assert!(menu[at - 1].is_separator() && menu[at + 1].is_separator());
    });
}

/// Edge case: the connection goes while the card is open. What the server
/// would have to do rests, and the menu says why.
#[gpui::test]
fn blocking_waits_for_the_connection(cx: &mut TestAppContext) {
    let mut b = Bench::new(cx);
    let block = |b: &mut Bench| {
        b.vcx.update(|_, cx| {
            let menu = person_menu(person(2), cx);
            let item = menu.iter().find(|i| i.label() == "Block").unwrap();
            (item.is_enabled(), item.detail_text().map(str::to_owned))
        })
    };
    assert_eq!(block(&mut b), (true, None));
    b.open(2);
    b.connected(false);
    let (enabled, why) = block(&mut b);
    assert!(!enabled && why.is_some_and(|w| w.contains("not connected")));
    b.click("profile-block");
    assert!(!b.drawn("block-person-confirm"));
    b.connected(true);
    b.click("profile-block");
    assert!(b.drawn("block-person-confirm"));
}

/// The own card says when the custom status goes. Of others the client does
/// not know it, and a time that has passed is not shown.
#[gpui::test]
fn the_own_card_says_when_the_status_clears(cx: &mut TestAppContext) {
    let mut b = Bench::new(cx);
    let clears = |b: &mut Bench, n: i64, ahead: i64| {
        let mut presence = PresenceRow::new(UserStatus::Online);
        presence.custom_status = Some("back at eight".into());
        presence.custom_until_ms = Some(now_unix_ms() + ahead);
        b.apply(vec![DeltaKind::PresenceChanged {
            user: person(n).user,
            presence: Arc::new(presence),
        }]);
        b.open(n);
        assert!(b.drawn("profile-custom-status"));
        let drawn = b.drawn("profile-status-clears");
        b.vcx.simulate_keystrokes("escape");
        drawn
    };
    assert!(clears(&mut b, 1, 3_600_000));
    assert!(!clears(&mut b, 1, -1_000));
    assert!(!clears(&mut b, 2, 3_600_000));
}

/// A press beside an open menu of the card closes the menu, not the card.
#[gpui::test]
fn a_press_beside_the_menu_keeps_the_card(cx: &mut TestAppContext) {
    let mut b = Bench::new(cx);
    b.fake.moderator.set(true);
    b.open(2);
    b.click("profile-role-add");
    let beside = point(px(20.), px(700.));
    b.vcx.simulate_click(beside, Modifiers::none());
    b.vcx.run_until_parked();
    assert_eq!(b.shown(), Some(person(2)));
    b.vcx.simulate_click(beside, Modifiers::none());
    b.vcx.run_until_parked();
    assert_eq!(b.shown(), None);
}

/// Edge case: the menu goes away while it is open, with the right to change
/// roles.
#[gpui::test]
fn a_menu_that_went_does_not_hold_the_card(cx: &mut TestAppContext) {
    let mut b = Bench::new(cx);
    b.fake.moderator.set(true);
    b.open(2);
    b.click("profile-role-add");
    b.fake.moderator.set(false);
    b.apply(vec![DeltaKind::TimeoutsChanged {
        timeouts: Vec::new().into(),
    }]);
    b.vcx.update(|w, _| w.refresh());
    b.vcx.run_until_parked();
    assert!(!b.drawn("profile-role-add"));
    let beside = point(px(20.), px(700.));
    b.vcx.simulate_click(beside, Modifiers::none());
    b.vcx.run_until_parked();
    assert_eq!(b.shown(), None);
}

/// The panel beside a direct message (UI-87): the status in words, no
/// buttons for what the direct message itself has, one entity while it is
/// asked for the same person, and its cross or Escape in it hides it.
#[gpui::test]
fn the_panel_beside_a_dm(cx: &mut TestAppContext) {
    let mut b = Bench::new(cx);
    b.fake.moderator.set(true);
    let hidden = b.dock(2);
    for part in [
        "profile-panel",
        "profile-status",
        "profile-note",
        "profile-report",
        "profile-block",
    ] {
        assert!(b.drawn(part), "{part}");
    }
    for part in [
        "profile-card",
        "profile-message",
        "profile-call",
        "profile-mention",
        "profile-role-add",
    ] {
        assert!(!b.drawn(part), "{part}");
    }
    let card = b.vcx.read_entity(&b.profiles, |p, _| p.docked().cloned());
    b.dock(2);
    let again = b.vcx.read_entity(&b.profiles, |p, _| p.docked().cloned());
    assert_eq!(card, again, "what is typed in it stays");

    b.click("profile-panel-close");
    assert_eq!(hidden.get(), 1);
    b.click("profile-name");
    b.vcx.simulate_keystrokes("escape");
    assert_eq!(hidden.get(), 2);
    b.dock(99);
    assert!(!b.drawn("profile-panel"), "not on the server's list");
}

/// A note saved on the card shows on the panel of the same person, unless
/// something is being typed there; the panel's own goes out when it turns
/// to somebody else.
#[gpui::test]
fn the_panel_and_the_card_share_the_note(cx: &mut TestAppContext) {
    let mut b = Bench::new(cx);
    b.dock(2);
    b.open(2);
    b.wait(READ_TAKES);
    b.type_note("likes tea");
    b.wait(SAVE_PAUSE);
    let docked = b.docked_note();
    let text = |b: &mut Bench| b.vcx.update(|_, cx| docked.value(cx).to_string());
    assert_eq!(text(&mut b), "likes tea");
    b.wait(SAVE_PAUSE);
    assert_eq!(b.asked().len(), 1, "it is not saved again");

    b.vcx.update(|w, cx| docked.focus(w, cx));
    b.vcx.simulate_input("!");
    b.vcx.run_until_parked();
    b.dock(3);
    assert_eq!(
        b.asked().last(),
        Some(&Asked::Note(person(2), "!likes tea".into()))
    );
}

#[path = "profiles/note_again.rs"]
mod note_again;

#[path = "profiles/other_window.rs"]
mod other_window;
