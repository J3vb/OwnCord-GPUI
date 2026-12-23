//! `feat-profiles` (L5): the profile card that opens beside a name
//! (`docs/design/UI-83.md`), the viewer's own note on it, and the menu of a
//! person.
//!
//! Every other screen opens both through `owncord_services::people` and does
//! not know this crate.
//!
//! Never: imports another feature; holds business rules (they live in
//! `owncord-viewmodel` and `owncord-client`).

pub mod card;
pub mod menu;
pub mod note;

use std::rc::Rc;

use gpui::{
    AnyWindowHandle, App, AppContext as _, Bounds, Context, Entity, FocusHandle, IntoElement,
    ParentElement as _, Pixels, Render, Subscription, Task, WeakEntity, Window, div,
};
use owncord_client::PrivacyError;
use owncord_services::{People, Person, init_people};
use owncord_ui::{
    ButtonKind, ConfirmDialog, Key, MenuItem, OverlayHost, Text, Toast, ToastKind, UserText,
};
use owncord_viewmodel::{ConnectionBadge, Member, SettingsTab, ViewModels};

use card::ProfileCard;

/// What a profile and a person's menu ask of the client.
pub trait ProfileActions: 'static {
    /// Reads the viewer's own note about `person`.
    fn note(&self, person: Person, cx: &mut App) -> Task<Result<String, PrivacyError>>;

    /// Saves `text` as that note and answers the stored one.
    fn set_note(
        &self,
        person: Person,
        text: String,
        cx: &mut App,
    ) -> Task<Result<String, PrivacyError>>;

    /// Blocks or unblocks `person`.
    fn set_blocked(
        &self,
        person: Person,
        blocked: bool,
        cx: &mut App,
    ) -> Task<Result<(), PrivacyError>>;

    /// Opens the direct message with `person`. A refusal tells the user.
    fn message(&self, person: Person, cx: &mut App);

    /// Opens the direct message with `person` and calls them there.
    fn call(&self, person: Person, cx: &mut App);

    /// What the viewer may do about `person` as a moderator, and reporting
    /// them; the windows open on `overlay`.
    fn moderate(&self, person: Person, overlay: &Entity<OverlayHost>, cx: &App) -> Vec<MenuItem>;

    /// The roles the viewer may give `person` or take from them, ticked when
    /// they have it.
    fn roles(&self, person: Person, cx: &App) -> Vec<MenuItem>;

    /// Whether ids can be copied (Settings > Advanced).
    fn developer_mode(&self) -> bool;
}

struct Open {
    card: Entity<ProfileCard>,
    person: Person,
    /// What had the focus before.
    back: Option<FocusHandle>,
}

/// Draws the open profile and the questions it asks over the main window.
pub struct Profiles {
    models: Entity<ViewModels>,
    actions: Rc<dyn ProfileActions>,
    overlay: Entity<OverlayHost>,
    open: Option<Open>,
    /// The window it is drawn in: a new main window starts without a card.
    window: Option<AnyWindowHandle>,
    _subscriptions: [Subscription; 2],
}

/// The profiles as the other screens reach them.
struct Opener(WeakEntity<Profiles>);

impl People for Opener {
    fn open(&self, person: Person, beside: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        drop(
            self.0
                .update(cx, |p, cx| p.open(person, beside, window, cx)),
        );
    }

    fn menu(&self, person: Person, cx: &App) -> Vec<MenuItem> {
        menu::items(&self.0, person, cx)
    }
}

/// Starts the profiles and lets every screen open them. The view belongs
/// over the main window's content.
pub fn start(
    models: Entity<ViewModels>,
    actions: Rc<dyn ProfileActions>,
    cx: &mut App,
) -> Entity<Profiles> {
    let profiles = cx.new(|cx| Profiles::new(models, actions, cx));
    init_people(Rc::new(Opener(profiles.downgrade())), cx);
    profiles
}

/// The row of `person` on their server.
fn member<'a>(models: &'a ViewModels, person: Person, cx: &'a App) -> Option<&'a Member> {
    models.members_of(person.session, cx)?.member(person.user)
}

/// Whether `person` is the viewer.
fn is_me(models: &ViewModels, person: Person, cx: &App) -> bool {
    models.servers.read(cx).user(person.session) == Some(person.user)
}

/// Why `person` cannot be messaged or called now.
fn talk_off(models: &ViewModels, person: Person, cx: &App) -> Option<Key> {
    let connected = (models.servers.read(cx).entry(person.session))
        .is_some_and(|e| e.badge == ConnectionBadge::Connected);
    if !connected {
        Some(Key::PersonOffline)
    } else if (models.blocks.read(cx)).is_blocked(person.session, person.user) {
        Some(Key::PersonBlockedReason)
    } else {
        None
    }
}

impl Profiles {
    fn new(
        models: Entity<ViewModels>,
        actions: Rc<dyn ProfileActions>,
        cx: &mut Context<Self>,
    ) -> Self {
        let m = models.read(cx);
        let (navigator, members) = (m.navigator.clone(), m.shown_members().clone());
        Self {
            models,
            actions,
            overlay: cx.new(OverlayHost::new),
            open: None,
            window: None,
            _subscriptions: [
                cx.observe(&navigator, |this, _, cx| this.follow(cx)),
                cx.observe(&members, |this, _, cx| this.follow(cx)),
            ],
        }
    }

    /// Whose profile is open.
    pub fn shown(&self) -> Option<Person> {
        self.open.as_ref().map(|o| o.person)
    }

    /// The open card.
    pub fn card(&self) -> Option<&Entity<ProfileCard>> {
        self.open.as_ref().map(|o| &o.card)
    }

    /// Opens the profile of `person` beside `beside`; nobody's when they are
    /// not on the server's list.
    pub fn open(
        &mut self,
        person: Person,
        beside: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if member(self.models.read(cx), person, cx).is_none() {
            return;
        }
        // One card at a time; the focus goes back to where it was first.
        let back = match self.take(cx) {
            Some(open) => open.back,
            None => window.focused(cx),
        };
        let (models, actions) = (self.models.clone(), Rc::clone(&self.actions));
        let layer = cx.entity().downgrade();
        let card =
            cx.new(|cx| ProfileCard::new(models, actions, layer, person, beside, window, cx));
        window.focus(&card.read(cx).focus_handle(), cx);
        self.window = Some(window.window_handle());
        self.open = Some(Open { card, person, back });
        cx.notify();
    }

    /// Closes the card and gives the focus back.
    pub fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(back) = self.take(cx).and_then(|open| open.back) {
            window.focus(&back, cx);
        }
    }

    fn take(&mut self, cx: &mut Context<Self>) -> Option<Open> {
        let open = self.open.take()?;
        open.card.update(cx, |c, cx| c.closed(cx));
        cx.notify();
        Some(open)
    }

    /// Closes the card once its server is not on screen or its person left.
    fn follow(&mut self, cx: &mut Context<Self>) {
        let Some(person) = self.shown() else {
            return;
        };
        let m = self.models.read(cx);
        if m.navigator.read(cx).session() != Some(person.session) || member(m, person, cx).is_none()
        {
            self.take(cx);
        }
    }

    pub(crate) fn message(&mut self, person: Person, window: &mut Window, cx: &mut Context<Self>) {
        self.close(window, cx);
        self.actions.message(person, cx);
    }

    pub(crate) fn call(&mut self, person: Person, window: &mut Window, cx: &mut Context<Self>) {
        self.close(window, cx);
        self.actions.call(person, cx);
    }

    pub(crate) fn mention(&mut self, person: Person, window: &mut Window, cx: &mut Context<Self>) {
        self.close(window, cx);
        window.defer(cx, move |window, cx| {
            if let Some(chat) = owncord_services::people_chat(cx) {
                chat.mention(person, window, cx);
            }
        });
    }

    /// Settings > Account, where the viewer changes their own profile.
    pub(crate) fn edit_own(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close(window, cx);
        let navigator = self.models.read(cx).navigator.clone();
        navigator.update(cx, |n, cx| {
            if n.open_settings(SettingsTab::Account) {
                cx.notify();
            }
        });
    }

    /// Unblocks `person`, or asks first and blocks them.
    pub(crate) fn toggle_block(
        &mut self,
        person: Person,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close(window, cx);
        let m = self.models.read(cx);
        let name = member(m, person, cx).map_or_else(String::new, |p| p.name.to_string());
        let name = UserText::new(name).0;
        let blocked = (m.blocks.read(cx)).is_blocked(person.session, person.user);
        let actions = Rc::clone(&self.actions);
        if blocked {
            set_blocked(&*actions, person, false, name, cx);
            return;
        }
        let words = |key: Key| Text::new(key).arg("name", name.clone());
        let (title, body) = (words(Key::PersonBlockTitle), words(Key::PersonBlockBody));
        ConfirmDialog::ask(
            &self.overlay,
            "block-person",
            title,
            vec![body],
            Text::new(Key::PersonBlock),
            ButtonKind::Danger,
            move |_, cx| set_blocked(&*actions, person, true, name.clone(), cx),
            window,
            cx,
        );
    }
}

/// Blocks or unblocks and tells how it went.
fn set_blocked(
    actions: &dyn ProfileActions,
    person: Person,
    blocked: bool,
    name: gpui::SharedString,
    cx: &mut App,
) {
    let task = actions.set_blocked(person, blocked, cx);
    cx.spawn(async move |cx| {
        let result = task.await;
        cx.update(|cx| {
            let done = if blocked {
                Key::PersonBlocked
            } else {
                Key::PersonUnblocked
            };
            let failed = if blocked {
                Key::PersonBlockFailed
            } else {
                Key::PersonUnblockFailed
            };
            let toast = match result {
                Ok(()) => Toast::new(ToastKind::Success, Text::new(done).arg("name", name)),
                Err(PrivacyError::RateLimited) => {
                    Toast::new(ToastKind::Error, Text::new(Key::ErrorRateLimited))
                }
                Err(_) => Toast::new(ToastKind::Error, Text::new(failed)),
            };
            toast.show(cx);
        });
    })
    .detach();
}

impl Render for Profiles {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.window != Some(window.window_handle()) {
            self.window = Some(window.window_handle());
            self.take(cx);
            // They only close in the window they were opened in.
            self.overlay.update(cx, |o, cx| o.clear(cx));
        }
        div()
            .children(self.open.as_ref().map(|o| o.card.clone()))
            .child(self.overlay.clone())
    }
}
