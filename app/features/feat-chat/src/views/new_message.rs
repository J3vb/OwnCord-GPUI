//! The "New message" picker of the Direct panel (design UI-12, D-134): a
//! port of the current client's `MemberPickerModal`. One picker covers both
//! cases: one pick opens the 1:1 DM, two or more create a group (with an
//! optional name, shown once the picks are a group). A refusal shows in the
//! dialog and keeps the picks and the typed name. Escape, Cancel and a click
//! on the scrim close it; Enter confirms when there is something to confirm.

use std::rc::Rc;

use gpui::{
    AnyWindowHandle, App, AppContext as _, Context, Entity, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, Styled as _, WeakEntity, Window, div,
    prelude::FluentBuilder as _,
};
use owncord_client::DmError;
use owncord_client::types::{SessionId, UserId};
use owncord_ui::{FieldEvent, Key, OverlayHost, Text, TextField, Theme};
use owncord_viewmodel::ViewModels;

use super::direct::DirectDock;
use super::group_dm::{MAX_GROUP_MEMBERS, MAX_GROUP_NAME_CHARS, Op, collapse_spaces, group_error};
use super::people_pick::{PeoplePick, PickEvent, candidates};
use super::shell::ServerShell;
use crate::ChatActions;
use owncord_ui::dialog::{buttons, close_later, error_line, frame, help, present, tell_if_closed};

/// Most people one can pick: a group holds ten, the viewer included.
const MAX_PICKS: usize = MAX_GROUP_MEMBERS - 1;

/// What the picker shows, for tests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewMessageView {
    /// The people listed, in order.
    pub listed: Vec<String>,
    /// The people picked, in the order they were picked.
    pub picked: Vec<UserId>,
    /// Whether the group name field is shown.
    pub name_shown: bool,
    /// The confirm button's label.
    pub confirm: String,
    /// The refusal line, when there is one.
    pub error: Option<String>,
    /// Whether a create is in flight.
    pub busy: bool,
}

/// "New Direct Message": search, pick up to nine people, Create.
pub(crate) struct NewMessageDialog {
    chat: Rc<dyn ChatActions>,
    models: Entity<ViewModels>,
    dock: WeakEntity<DirectDock>,
    host: WeakEntity<OverlayHost>,
    window: AnyWindowHandle,
    /// The server the picker was opened for: every request goes there, and
    /// the picker closes when the viewer leaves it.
    session: SessionId,
    people: Entity<PeoplePick>,
    name: TextField,
    error: Option<Text>,
    busy: bool,
    _subscriptions: Vec<gpui::Subscription>,
}

impl NewMessageDialog {
    /// Opens the picker over `shell`'s overlay for `session`.
    pub(crate) fn open(
        shell: &ServerShell,
        session: SessionId,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<Self> {
        let (chat, host, models) = (
            Rc::clone(&shell.chat),
            shell.overlay.clone(),
            shell.models.clone(),
        );
        let dock = shell.dock().downgrade();
        // The members of the server but the viewer.
        let people = {
            let of = models.clone();
            PeoplePick::new(
                "new-message",
                &models,
                move |cx| {
                    let m = of.read(cx);
                    let me = m.servers.read(cx).user(session);
                    (candidates(m, session, |u| Some(u) == me, cx), MAX_PICKS)
                },
                window,
                cx,
            )
        };
        let name = TextField::new(
            Text::new(Key::PickerGroupNamePlaceholder),
            false,
            window,
            cx,
        );
        let handle = window.window_handle();
        let dialog = cx.new(|cx| {
            let picking = cx.subscribe(&people, |this: &mut Self, _, ev, cx| match ev {
                PickEvent::Picked => {
                    this.error = None;
                    cx.notify();
                }
                PickEvent::Submit => this.confirm(cx),
            });
            let naming = name.subscribe(window, cx, |this: &mut Self, ev, _, cx| {
                match ev {
                    // Typing clears a refusal, as editing the field does.
                    FieldEvent::Changed => {
                        if this.error.take().is_some() {
                            cx.notify();
                        }
                    }
                    FieldEvent::Submit => this.confirm(cx),
                }
            });
            // Who is on the server and which one the viewer is on both move
            // under the picker.
            let (members, navigator) = {
                let m = models.read(cx);
                (m.shown_members().clone(), m.navigator.clone())
            };
            let subs = vec![
                picking,
                naming,
                cx.observe(&members, |_, _, cx| cx.notify()),
                cx.observe(&navigator, |this, _, cx| {
                    if !this.on_session(cx) {
                        close_later(&this.host, cx.entity_id(), this.window, cx);
                    }
                }),
            ];
            Self {
                chat,
                models,
                dock,
                host: host.downgrade(),
                window: handle,
                session,
                people,
                name,
                error: None,
                busy: false,
                _subscriptions: subs,
            }
        });
        present(&host, &dialog, window, cx);
        dialog.update(cx, |d, cx| {
            d.people.read(cx).search().focus(window, cx);
        });
        dialog
    }

    /// Whether the viewer is still on the server the picker was opened for.
    fn on_session(&self, cx: &App) -> bool {
        self.models.read(cx).navigator.read(cx).session() == Some(self.session)
    }

    /// The button's label: one pick is a DM, more are a group of them and
    /// the viewer.
    fn confirm_label(picks: usize) -> Text {
        if picks >= 2 {
            Text::new(Key::PickerCreateGroup).arg("count", (picks + 1).to_string())
        } else {
            Text::new(Key::PickerCreate)
        }
    }

    /// What the picker shows (tests).
    pub(crate) fn view(&self, cx: &App) -> NewMessageView {
        let people = self.people.read(cx);
        let picked = people.picked(cx);
        NewMessageView {
            listed: people
                .listed(cx)
                .iter()
                .map(|c| c.name.to_string())
                .collect(),
            name_shown: picked.len() >= 2,
            confirm: Self::confirm_label(picked.len()).resolve().to_string(),
            picked,
            error: self.error.as_ref().map(|e| e.resolve().to_string()),
            busy: self.busy,
        }
    }

    /// Enter or the button: one pick opens the DM, two or more ask the
    /// client for a group.
    fn confirm(&mut self, cx: &mut Context<Self>) {
        // A create is in flight: a second Enter must not send another.
        if self.busy {
            return;
        }
        // The viewer may have left the server under the picker: send nothing.
        if !self.on_session(cx) {
            close_later(&self.host, cx.entity_id(), self.window, cx);
            return;
        }
        // Whoever left the server since is not asked for.
        let picked = self.people.read(cx).picked(cx);
        let session = self.session;
        match *picked.as_slice() {
            [] => {}
            [user] => {
                self.chat.open_dm(session, user, cx);
                close_later(&self.host, cx.entity_id(), self.window, cx);
            }
            _ => self.create(picked, cx),
        }
    }

    /// Asks for the group with the picks and the collapsed name.
    fn create(&mut self, picked: Vec<UserId>, cx: &mut Context<Self>) {
        // Collapsed like the server stores it: what is checked is what is sent.
        let name = collapse_spaces(&self.name.value(cx));
        if name.chars().count() > MAX_GROUP_NAME_CHARS {
            self.error = Some(
                Text::new(Key::LimitGroupNameTooLong).arg("max", MAX_GROUP_NAME_CHARS.to_string()),
            );
            cx.notify();
            return;
        }
        self.set_busy(true, cx);
        self.error = None;
        cx.notify();
        let session = self.session;
        let asked_at = self.models.read(cx).navigator.read(cx).on_screen();
        let me = cx.entity().downgrade();
        let (dock, window) = (self.dock.clone(), self.window);
        self.chat.create_group_dm(
            session,
            picked,
            name,
            Box::new(move |result, cx| match result {
                Ok(channel) => {
                    // The group is shown whether or not the picker is still
                    // up, and only while the viewer is on its server and
                    // opened nothing else. In a later step: the answer may
                    // come from inside a window update (G-413).
                    cx.defer(move |cx| {
                        drop(window.update(cx, |_, window, cx| {
                            let narrow = DirectDock::narrow(window, cx);
                            drop(dock.update(cx, |d, cx| {
                                d.show_asked(session, channel, asked_at, narrow, cx);
                            }));
                        }));
                    });
                    drop(me.update(cx, |d, cx| {
                        d.set_busy(false, cx);
                        close_later(&d.host, cx.entity_id(), d.window, cx);
                    }));
                }
                Err(e) => {
                    let told = me.update(cx, |d, cx| d.refused(e, cx));
                    let why = Text::new(group_error(e, Op::Create));
                    tell_if_closed(&told, Some(why), cx);
                }
            }),
            cx,
        );
    }

    fn set_busy(&mut self, busy: bool, cx: &mut Context<Self>) {
        self.busy = busy;
        self.people.update(cx, |p, cx| p.set_locked(busy, cx));
    }

    /// The refusal: its words show in place and the picks and the name stay.
    fn refused(&mut self, e: DmError, cx: &mut Context<Self>) {
        self.set_busy(false, cx);
        self.error = Some(Text::new(group_error(e, Op::Create)));
        cx.notify();
    }
}

impl Render for NewMessageDialog {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let picks = self.people.read(cx).picked(cx).len();
        let is_group = picks >= 2;
        let me = cx.entity().downgrade();
        let (cancel, create) = (me.clone(), me);
        let (host, window) = (self.host.clone(), self.window);
        frame(&t, Text::new(Key::PickerTitle))
            .child(help(
                &t,
                Text::new(Key::PickerGroupHint).arg("max", MAX_PICKS.to_string()),
            ))
            .child(self.people.clone())
            // The name appears once the picks are a group: the server does
            // not name a two-person DM.
            .when(is_group, |d| {
                d.child(
                    div()
                        .mt(t.space.s3)
                        .child(
                            div()
                                .debug_selector(|| "new-message-name".into())
                                .child(self.name.render("new-message-name-input".into())),
                        )
                        .child(
                            div()
                                .mt(t.space.s1)
                                .text_size(t.text.xs)
                                .font_weight(FontWeight::NORMAL)
                                .text_color(c.text_muted)
                                .child(
                                    Text::new(Key::LimitLineHint)
                                        .arg("max", MAX_GROUP_NAME_CHARS.to_string())
                                        .resolve(),
                                ),
                        ),
                )
            })
            .when_some(self.error.clone(), |d, e| {
                d.child(error_line(&t, "new-message-error", e))
            })
            .child(buttons(
                &t,
                "new-message",
                Self::confirm_label(picks),
                picks > 0,
                self.busy,
                move |_, cx| {
                    drop(cancel.update(cx, |_, cx| close_later(&host, cx.entity_id(), window, cx)));
                },
                move |_, cx| {
                    drop(create.update(cx, |d, cx| d.confirm(cx)));
                },
            ))
    }
}

impl ServerShell {
    /// "+" in the Direct panel: the new message picker of the viewer's
    /// server (a second one does not stack over the first).
    pub fn open_new_message(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(session) = self.session(cx) else {
            return;
        };
        if self.overlay.read(cx).depth() > 0 {
            return;
        }
        let dialog = NewMessageDialog::open(self, session, window, cx);
        self.group.picker = Some(dialog.downgrade());
    }

    /// The new message picker's rows, picks and refusal while it is open
    /// (tests).
    pub fn new_message_dialog(&self, cx: &App) -> Option<NewMessageView> {
        let d = self.group.picker.as_ref()?.upgrade()?;
        Some(d.read(cx).view(cx))
    }
}
