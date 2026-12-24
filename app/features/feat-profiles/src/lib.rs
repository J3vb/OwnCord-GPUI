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
mod home;
pub mod menu;
pub mod note;

use std::rc::Rc;

use gpui::{
    AnyView, AnyWindowHandle, App, AppContext as _, Bounds, Context, Entity, FocusHandle,
    IntoElement, ParentElement as _, Pixels, Render, Styled as _, Subscription, Task, WeakEntity,
    Window, div,
};
use owncord_client::PrivacyError;
use owncord_services::{HidePanel, People, Person, init_people};
use owncord_ui::{
    ButtonKind, ConfirmDialog, Key, MenuItem, OverlayHost, Text, Toast, ToastKind, UserText,
};
use owncord_viewmodel::{ConnectionBadge, Member, SettingsTab, ViewModels};

use card::{ProfileCard, Shape};
use note::{NoteField, NoteSaved};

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

    /// Brings the main window to the front.
    fn show_main_window(&self, cx: &mut App);
}

/// The profile beside a direct message.
struct Panel {
    card: Entity<ProfileCard>,
    person: Person,
    window: AnyWindowHandle,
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
    panel: Option<Panel>,
    /// The window it is drawn in: a new main window starts without a card.
    window: Option<AnyWindowHandle>,
    _subscriptions: [Subscription; 2],
}

/// The profiles as the other screens reach them.
struct Opener(WeakEntity<Profiles>);

impl People for Opener {
    fn open(&self, person: Person, beside: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        home::open(&self.0, person, beside, window, cx);
    }

    fn panel(
        &self,
        person: Person,
        hide: HidePanel,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<AnyView> {
        (self.0.update(cx, |p, cx| p.panel(person, hide, window, cx))).ok()?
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
            panel: None,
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
        let layer = (cx.entity().downgrade(), self.overlay.clone());
        let shape = Shape::Beside(beside);
        let card = cx.new(|cx| ProfileCard::new(models, actions, layer, person, shape, window, cx));
        self.share_note(&card, window, cx);
        window.focus(&card.read(cx).focus_handle(), cx);
        self.window = Some(window.window_handle());
        self.open = Some(Open { card, person, back });
        cx.notify();
    }

    /// The profile of `person` as a panel, made once and kept until another
    /// person or another window asks.
    fn panel(
        &mut self,
        person: Person,
        hide: HidePanel,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyView> {
        let here = window.window_handle();
        if let Some(p) = &self.panel
            && (p.person, p.window) == (person, here)
        {
            return Some(p.card.clone().into());
        }
        if let Some(old) = self.panel.take() {
            old.card.update(cx, |c, cx| c.closed(cx));
        }
        member(self.models.read(cx), person, cx)?;
        let (models, actions) = (self.models.clone(), Rc::clone(&self.actions));
        let layer = (cx.entity().downgrade(), self.overlay.clone());
        let shape = Shape::Panel(hide);
        let card = cx.new(|cx| ProfileCard::new(models, actions, layer, person, shape, window, cx));
        self.share_note(&card, window, cx);
        let view = card.clone().into();
        self.panel = Some(Panel {
            card,
            person,
            window: here,
        });
        Some(view)
    }

    /// The panel's profile.
    pub fn docked(&self) -> Option<&Entity<ProfileCard>> {
        self.panel.as_ref().map(|p| &p.card)
    }

    /// A note saved on `card` shows on the other profile of that person.
    fn share_note(&self, card: &Entity<ProfileCard>, window: &Window, cx: &mut Context<Self>) {
        let Some(note) = card.read(cx).note().cloned() else {
            return;
        };
        let person = card.read(cx).person();
        cx.subscribe_in(
            &note,
            window,
            move |this, from, ev: &NoteSaved, window, cx| {
                let open = this.open.as_ref().map(|o| (o.person, &o.card));
                let docked = this.panel.as_ref().map(|p| (p.person, &p.card));
                let others: Vec<Entity<NoteField>> = [open, docked]
                    .into_iter()
                    .flatten()
                    .filter(|(whose, _)| *whose == person)
                    .filter_map(|(_, card)| card.read(cx).note().cloned())
                    .filter(|other| other != from)
                    .collect();
                for other in others {
                    other.update(cx, |n, cx| n.follow(&ev.0, window, cx));
                }
            },
        )
        .detach();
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
        // As large as the window: a dialog takes its size and place from here.
        div()
            .absolute()
            .inset_0()
            .children(self.open.as_ref().map(|o| o.card.clone()))
            .child(self.overlay.clone())
    }
}
