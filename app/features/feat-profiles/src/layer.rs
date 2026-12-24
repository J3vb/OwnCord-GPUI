//! The layer over the main window that draws the open profile, the panel
//! beside a direct message and the questions they ask.

use std::rc::Rc;

use gpui::{
    AnyView, AnyWindowHandle, App, AppContext as _, Bounds, Context, Entity, EntityId, FocusHandle,
    IntoElement, ParentElement as _, Pixels, Render, Styled as _, Subscription, WeakEntity, Window,
    div,
};
use owncord_client::PrivacyError;
use owncord_services::{HidePanel, People, Person};
use owncord_ui::{
    ButtonKind, ConfirmDialog, Key, MenuItem, OverlayHost, Question, Text, Toast, ToastKind,
    UserText,
};
use owncord_viewmodel::{ConnectionBadge, Member, SettingsTab, ViewModels};

use crate::card::{ProfileCard, Shape};
use crate::note::{NoteField, NoteSaved};
use crate::{ProfileActions, home, menu};

/// The profile beside a direct message.
struct Panel {
    card: Entity<ProfileCard>,
    person: Person,
    window: AnyWindowHandle,
    /// Names the time it is on screen without a break.
    showing: EntityId,
}

struct Open {
    card: Entity<ProfileCard>,
    person: Person,
    /// What had the focus before.
    back: Option<FocusHandle>,
}

/// Draws the open profile and the questions it asks over the main window.
pub struct Profiles {
    pub(crate) models: Entity<ViewModels>,
    pub(crate) actions: Rc<dyn ProfileActions>,
    pub(crate) overlay: Entity<OverlayHost>,
    open: Option<Open>,
    panel: Option<Panel>,
    /// The window it is drawn in: a new main window starts without a card.
    pub(crate) window: Option<AnyWindowHandle>,
    _subscriptions: [Subscription; 2],
}

/// The profiles as the other screens reach them.
pub(crate) struct Opener(pub(super) WeakEntity<Profiles>);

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

/// The row of `person` on their server.
pub(crate) fn member<'a>(
    models: &'a ViewModels,
    person: Person,
    cx: &'a App,
) -> Option<&'a Member> {
    models.members_of(person.session, cx)?.member(person.user)
}

/// Whether `person` is the viewer.
pub(crate) fn is_me(models: &ViewModels, person: Person, cx: &App) -> bool {
    models.servers.read(cx).user(person.session) == Some(person.user)
}

/// Whether the server of `person` is connected.
pub(crate) fn connected(models: &ViewModels, person: Person, cx: &App) -> bool {
    (models.servers.read(cx).entry(person.session))
        .is_some_and(|e| e.badge == ConnectionBadge::Connected)
}

/// Why nothing can be asked of the server of `person` now.
pub(crate) fn offline(models: &ViewModels, person: Person, cx: &App) -> Option<Key> {
    (!connected(models, person, cx)).then_some(Key::PersonOffline)
}

/// Why `person` cannot be messaged or called now.
pub(crate) fn talk_off(models: &ViewModels, person: Person, cx: &App) -> Option<Key> {
    let blocked = (models.blocks.read(cx)).is_blocked(person.session, person.user);
    offline(models, person, cx).or(blocked.then_some(Key::PersonBlockedReason))
}

impl Profiles {
    pub(super) fn new(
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
    /// person or another window asks. Asked for in every frame that shows it:
    /// after a break its note is read again.
    fn panel(
        &mut self,
        person: Person,
        hide: HidePanel,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyView> {
        let here = window.window_handle();
        // The window drops this in the first frame that does not ask for it.
        let showing = (window.use_keyed_state("docked-profile", cx, |_, _| ())).entity_id();
        if let Some(p) = &mut self.panel
            && (p.person, p.window) == (person, here)
        {
            if std::mem::replace(&mut p.showing, showing) != showing {
                (p.card).update(cx, |c, cx| c.read_note_again(window, cx));
            }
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
            showing,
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
        ConfirmDialog::ask(
            &self.overlay,
            "block-person",
            block_question(&name),
            ButtonKind::Danger,
            move |_, cx| set_blocked(&*actions, person, true, name.clone(), cx),
            window,
            cx,
        );
    }
}

/// Whether to block `name`.
fn block_question(name: &gpui::SharedString) -> Question {
    let words = |key| Text::new(key).arg("name", name.clone());
    Question::new(
        words(Key::PersonBlockTitle),
        words(Key::PersonBlockBody),
        Key::PersonBlock,
    )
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
                Err(PrivacyError::Unconfirmed) => {
                    Toast::new(ToastKind::Error, Text::new(Key::AccountUnconfirmed))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_block_names_who() {
        let of = |key| Text::new(key).arg("name", "Kai");
        let (title, body) = (of(Key::PersonBlockTitle), of(Key::PersonBlockBody));
        let question = Question::new(title, body, Key::PersonBlock);
        assert_eq!(block_question(&"Kai".into()), question);
    }
}
