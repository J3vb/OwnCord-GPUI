//! The "New message" picker of the Direct panel (design UI-12, D-134): a
//! port of the current client's `MemberPickerModal`. One picker covers both
//! cases: one pick opens the 1:1 DM, two or more create a group (with an
//! optional name, shown once the picks are a group). A refusal shows in the
//! dialog and keeps the picks and the typed name. Escape, Cancel and a click
//! on the scrim close it; Enter confirms when there is something to confirm.

use std::rc::Rc;

use gpui::{
    AnyWindowHandle, App, AppContext as _, Context, Entity, FocusHandle, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement as _, Render,
    StatefulInteractiveElement as _, Styled as _, WeakEntity, Window, div,
    prelude::FluentBuilder as _, px,
};
use owncord_client::DmError;
use owncord_client::types::{SessionId, UserId};
use owncord_ui::components::Avatar;
use owncord_ui::kit::{IconName, icon};
use owncord_ui::{FieldEvent, Key, OverlayHost, Text, TextField, Theme};
use owncord_viewmodel::ViewModels;

use super::direct::DirectDock;
use super::group_dialogs::{buttons, candidates_in, close_later, error_line, frame, help, present};
use super::group_dm::{MAX_GROUP_NAME_CHARS, Op, collapse_spaces, group_error};
use super::shell::ServerShell;
use crate::ChatActions;

/// Most people one can pick: a new group takes two to eight others
/// (`POST /dms/group`); Add People can grow it to ten later.
const MAX_PICKS: usize = 8;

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
    back: Option<FocusHandle>,
    /// The server the picker was opened for: every request goes there, and
    /// the picker closes when the viewer leaves it.
    session: SessionId,
    search: TextField,
    name: TextField,
    picked: Vec<UserId>,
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
        let search = TextField::new(Text::new(Key::PickerSearch), false, window, cx);
        let name = TextField::new(
            Text::new(Key::PickerGroupNamePlaceholder),
            false,
            window,
            cx,
        );
        let handle = window.window_handle();
        let dialog = cx.new(|cx| {
            let typing = search.subscribe(window, cx, |this: &mut Self, ev, window, cx| match ev {
                FieldEvent::Changed => cx.notify(),
                FieldEvent::Submit => this.confirm(window, cx),
            });
            let naming = name.subscribe(window, cx, |this: &mut Self, ev, window, cx| {
                match ev {
                    // Typing clears a refusal, as editing the field does.
                    FieldEvent::Changed => {
                        if this.error.take().is_some() {
                            cx.notify();
                        }
                    }
                    FieldEvent::Submit => this.confirm(window, cx),
                }
            });
            // Who is online moves under the picker; so does the server the
            // viewer is on.
            let (members, navigator) = {
                let m = models.read(cx);
                (m.members.clone(), m.navigator.clone())
            };
            let subs = vec![
                typing,
                naming,
                cx.observe(&members, |_, _, cx| cx.notify()),
                cx.observe(&navigator, |this, _, cx| {
                    if !this.on_session(cx) {
                        close_later(&this.host, this.window, this.back.clone(), cx);
                    }
                }),
            ];
            Self {
                chat,
                models,
                dock,
                host: host.downgrade(),
                window: handle,
                back: None,
                session,
                search,
                name,
                picked: Vec::new(),
                error: None,
                busy: false,
                _subscriptions: subs,
            }
        });
        let back = present(&host, &dialog, window, cx);
        dialog.update(cx, |d, cx| {
            d.back = back;
            d.search.focus(window, cx);
        });
        dialog
    }

    /// Whether the viewer is still on the server the picker was opened for.
    fn on_session(&self, cx: &App) -> bool {
        self.models.read(cx).navigator.read(cx).session() == Some(self.session)
    }

    /// The members of the server but the viewer, whose name holds `query`.
    fn people(&self, query: &str, cx: &App) -> Vec<super::group_dialogs::Candidate> {
        let m = self.models.read(cx);
        let me = m.servers.read(cx).user(self.session);
        candidates_in(m, self.session, |u| Some(u) == me, query, cx)
    }

    /// The button's label: one pick is a DM, more are a group of them and
    /// the viewer.
    fn confirm_label(&self) -> Text {
        if self.picked.len() >= 2 {
            Text::new(Key::PickerCreateGroup).arg("count", (self.picked.len() + 1).to_string())
        } else {
            Text::new(Key::PickerCreate)
        }
    }

    /// What the picker shows (tests).
    pub(crate) fn view(&self, cx: &App) -> NewMessageView {
        NewMessageView {
            listed: self
                .people(&self.search.value(cx), cx)
                .into_iter()
                .map(|c| c.name.to_string())
                .collect(),
            picked: self.picked.clone(),
            name_shown: self.picked.len() >= 2,
            confirm: self.confirm_label().resolve().to_string(),
            error: self.error.as_ref().map(|e| e.resolve().to_string()),
            busy: self.busy,
        }
    }

    fn toggle(&mut self, user: UserId, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        if let Some(at) = self.picked.iter().position(|u| *u == user) {
            self.picked.remove(at);
        } else if self.picked.len() < MAX_PICKS {
            self.picked.push(user);
        } else {
            return;
        }
        self.error = None;
        cx.notify();
    }

    /// Enter or the button: one pick opens the DM, two or more ask the
    /// client for a group.
    fn confirm(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        // A create is in flight: a second Enter must not send another.
        if self.busy || self.picked.is_empty() {
            return;
        }
        // The viewer may have left the server under the picker: send nothing.
        if !self.on_session(cx) {
            close_later(&self.host, self.window, self.back.clone(), cx);
            return;
        }
        // Whoever left the server since is not asked for.
        let here: Vec<UserId> = self.people("", cx).iter().map(|c| c.user).collect();
        self.picked.retain(|u| here.contains(u));
        let session = self.session;
        match self.picked.as_slice() {
            [] => cx.notify(),
            [user] => {
                let user = *user;
                self.chat.open_dm(session, user, cx);
                close_later(&self.host, self.window, self.back.clone(), cx);
            }
            _ => self.create(cx),
        }
    }

    /// Asks for the group with the picks and the collapsed name.
    fn create(&mut self, cx: &mut Context<Self>) {
        // Collapsed like the server stores it: what is checked is what is sent.
        let name = collapse_spaces(&self.name.value(cx));
        if name.chars().count() > MAX_GROUP_NAME_CHARS {
            self.error = Some(
                Text::new(Key::LimitGroupNameTooLong).arg("max", MAX_GROUP_NAME_CHARS.to_string()),
            );
            cx.notify();
            return;
        }
        self.busy = true;
        self.error = None;
        cx.notify();
        let session = self.session;
        let me = cx.entity().downgrade();
        let (dock, window) = (self.dock.clone(), self.window);
        self.chat.create_group_dm(
            session,
            self.picked.clone(),
            name,
            Box::new(move |result, cx| match result {
                Ok(channel) => {
                    // The group is shown whether or not the picker is still
                    // up, and only while the viewer is on its server. In a
                    // later step: the answer may come from inside a window
                    // update (G-413).
                    cx.defer(move |cx| {
                        drop(window.update(cx, |_, window, cx| {
                            let narrow = DirectDock::narrow(window);
                            drop(dock.update(cx, |d, cx| {
                                d.show_created(session, channel, narrow, cx);
                            }));
                        }));
                    });
                    drop(me.update(cx, |d, cx| {
                        d.busy = false;
                        close_later(&d.host, d.window, d.back.clone(), cx);
                    }));
                }
                Err(e) => drop(me.update(cx, |d, cx| d.refused(e, cx))),
            }),
            cx,
        );
    }

    /// The refusal: its words show in place and the picks and the name stay.
    fn refused(&mut self, e: DmError, cx: &mut Context<Self>) {
        self.busy = false;
        self.error = Some(Text::new(group_error(e, Op::Create)));
        cx.notify();
    }
}

impl Render for NewMessageDialog {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        // Someone picked who left the server has no row to unpick: drop them,
        // so they hold no slot.
        let here: Vec<UserId> = self.people("", cx).iter().map(|c| c.user).collect();
        self.picked.retain(|u| here.contains(u));
        let list = self.people(&self.search.value(cx), cx);
        let me = cx.entity().downgrade();
        let rows: Vec<_> = list
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let (user, on) = (p.user, self.picked.contains(&p.user));
                let dialog = me.clone();
                div()
                    .id(("new-message-pick", i))
                    .debug_selector(move || format!("new-message-pick-{i}"))
                    .flex_none()
                    .h(px(44.))
                    .px(t.space.s2)
                    .flex()
                    .items_center()
                    .gap(t.space.s3)
                    .rounded(t.radius.sm)
                    .cursor_pointer()
                    .when(on, |d| d.bg(c.bg_active))
                    .hover(move |s| s.bg(c.bg_hover))
                    .on_click(move |_, _, cx| {
                        drop(dialog.update(cx, |d, cx| d.toggle(user, cx)));
                    })
                    .child(Avatar::new(p.name.clone(), px(28.)).status(p.status, c.bg_primary))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(t.text.md)
                            .text_color(c.header_primary)
                            .child(p.name.clone()),
                    )
                    .when(on, |d| {
                        d.child(
                            div()
                                .debug_selector(move || format!("new-message-picked-{i}"))
                                .flex_none()
                                .text_color(c.accent_text)
                                .child(icon(IconName::Check).size(px(16.))),
                        )
                    })
                    .into_any_element()
            })
            .collect();
        let empty = rows.is_empty();
        let is_group = self.picked.len() >= 2;
        let (cancel, create) = (me.clone(), me);
        let (host, window, back) = (self.host.clone(), self.window, self.back.clone());
        frame(&t, Text::new(Key::PickerTitle))
            .child(help(
                &t,
                Text::new(Key::PickerGroupHint).arg("max", MAX_PICKS.to_string()),
            ))
            .child(
                div()
                    .debug_selector(|| "new-message-search".into())
                    .child(self.search.render("new-message-search-input".into())),
            )
            .child(
                div()
                    .id("new-message-list")
                    .debug_selector(|| "new-message-list".into())
                    .mt(t.space.s2)
                    .max_h(px(300.))
                    .min_h(px(44.))
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .children(rows)
                    .when(empty, |d| {
                        d.child(
                            div()
                                .debug_selector(|| "new-message-empty".into())
                                .p(t.space.s3)
                                .text_size(t.text.md)
                                .text_color(c.text_muted)
                                .child(Text::new(Key::PickerNoMatches).resolve()),
                        )
                    }),
            )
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
                self.confirm_label(),
                !self.picked.is_empty(),
                self.busy,
                move |_, cx| {
                    drop(cancel.update(cx, |_, cx| close_later(&host, window, back.clone(), cx)));
                },
                move |window, cx| {
                    drop(create.update(cx, |d, cx| d.confirm(window, cx)));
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
