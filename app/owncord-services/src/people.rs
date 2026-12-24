//! Opening someone's profile, or their menu, from any screen. The lists,
//! the chat and the calls only name the [`Person`]; `feat-profiles` draws
//! both and the chat takes the mention, each registered here once.

use std::rc::Rc;

use gpui::{AnyView, App, Bounds, Global, Pixels, Window};
use owncord_client::types::{ChannelId, SessionId, UserId};
use owncord_ui::{MenuItem, OnPerson};

/// Someone on a server the user is signed in to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Person {
    /// The server's session.
    pub session: SessionId,
    /// Who.
    pub user: UserId,
}

/// Hides a [`profile_panel`].
pub type HidePanel = Rc<dyn Fn(&mut Window, &mut App)>;

/// What draws profiles.
pub trait People: 'static {
    /// Opens the profile of `person` beside `beside`, in window coordinates.
    fn open(&self, person: Person, beside: Bounds<Pixels>, window: &mut Window, cx: &mut App);

    /// The profile of `person` as a panel; `hide` runs when the user closes it.
    fn panel(
        &self,
        person: Person,
        hide: HidePanel,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<AnyView>;

    /// The menu of `person`.
    fn menu(&self, person: Person, cx: &App) -> Vec<MenuItem>;
}

/// What the chat does for a profile or a menu.
pub trait PeopleChat: 'static {
    /// Whether a message box can take a mention of `person` now.
    fn can_mention(&self, person: Person, cx: &App) -> bool;

    /// Puts a mention of `person` in that message box and focuses it.
    fn mention(&self, person: Person, window: &mut Window, cx: &mut App);

    /// Joins the voice channel `channel` of the server on screen.
    fn join_room(&self, channel: ChannelId, cx: &mut App);

    /// What a moderator can do to `person` in the voice channel they are in:
    /// nothing for anybody else, and nothing for the user's own person.
    fn voice_items(&self, person: Person, cx: &App) -> Vec<MenuItem>;
}

#[derive(Default)]
struct Registered {
    people: Option<Rc<dyn People>>,
    chat: Option<Rc<dyn PeopleChat>>,
}

impl Global for Registered {}

/// Draws profiles with `people` from now on.
pub fn init_people(people: Rc<dyn People>, cx: &mut App) {
    cx.default_global::<Registered>().people = Some(people);
}

/// Mentions people in `chat` from now on.
pub fn set_people_chat(chat: Rc<dyn PeopleChat>, cx: &mut App) {
    cx.default_global::<Registered>().chat = Some(chat);
}

/// The chat that takes mentions, once there is one.
pub fn people_chat(cx: &App) -> Option<Rc<dyn PeopleChat>> {
    cx.try_global::<Registered>()?.chat.clone()
}

/// Opens the profile of `person` beside `beside`, in window coordinates.
pub fn open_profile(person: Person, beside: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
    let people = cx.try_global::<Registered>().and_then(|r| r.people.clone());
    if let Some(people) = people {
        people.open(person, beside, window, cx);
    }
}

/// The profile of `person` as a panel beside their direct message, the same
/// one until it is asked for another person. `None` when they are not on the
/// server's list and before [`init_people`].
pub fn profile_panel(
    person: Person,
    hide: HidePanel,
    window: &mut Window,
    cx: &mut App,
) -> Option<AnyView> {
    let people = cx.try_global::<Registered>()?.people.clone()?;
    people.panel(person, hide, window, cx)
}

/// A press that opens the profile of `person` beside what was pressed.
#[must_use]
pub fn opens_profile(person: Person) -> OnPerson {
    Rc::new(move |beside, window, cx| open_profile(person, beside, window, cx))
}

/// The menu of `person`; empty before [`init_people`].
pub fn person_menu(person: Person, cx: &App) -> Vec<MenuItem> {
    cx.try_global::<Registered>()
        .and_then(|r| r.people.clone())
        .map_or_else(Vec::new, |p| p.menu(person, cx))
}
