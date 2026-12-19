//! The two group DM dialogs that take input (D-133): "Rename Group" (one
//! text line) and "Add People" (a search box and a pick list). Both show a
//! refusal in place and keep what was typed or picked; both are overlays of
//! the shell, so Escape and a click on the scrim close them.

use std::rc::Rc;

use gpui::{
    AnyWindowHandle, App, AppContext as _, Context, Entity, FocusHandle, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, WeakEntity, Window, div,
    prelude::FluentBuilder as _, px,
};
use owncord_client::types::{ChannelId, SessionId, UserId, UserStatus};
use owncord_ui::components::Avatar;
use owncord_ui::kit::{IconName, icon};
use owncord_ui::{
    Button, ButtonKind, FieldEvent, Key, OverlayHost, Text, TextField, Theme, ThemeTokens,
};
use owncord_viewmodel::ViewModels;

use super::group_dm::{GroupView, MAX_GROUP_NAME_CHARS, collapse_spaces, group_error, group_view};
use super::shell::ServerShell;
use crate::{ChatActions, DmAction};

/// Shows `view` on `host` as a dialog: Escape and a click on the scrim
/// close it, and the focus goes back to what had it. Returns where the
/// focus came from, for the dialog's own way out.
pub(super) fn present<V: Render>(
    host: &Entity<OverlayHost>,
    view: &Entity<V>,
    window: &mut Window,
    cx: &mut App,
) -> Option<FocusHandle> {
    let back = window.focused(cx);
    let refocus = {
        let back = back.clone();
        move |window: &mut Window, cx: &mut App| {
            if let Some(f) = &back {
                window.focus(f, cx);
            }
        }
    };
    host.update(cx, |o, cx| {
        o.push(view.clone().into(), Some(Box::new(refocus)), window, cx);
    });
    back
}

/// Closes the dialog on top of `host` the way the dialog's own button does,
/// once the current update is over (the answer of a request comes from
/// anywhere).
pub(super) fn close_later(
    host: &WeakEntity<OverlayHost>,
    window: AnyWindowHandle,
    back: Option<FocusHandle>,
    cx: &mut App,
) {
    let host = host.clone();
    cx.defer(move |cx| {
        drop(window.update(cx, |_, window, cx| {
            drop(host.update(cx, |o, cx| o.close_top(cx)));
            if let Some(f) = &back {
                window.focus(f, cx);
            }
        }));
    });
}

/// The dialog's box: a title and the rows under it.
pub(super) fn frame(t: &ThemeTokens, title: Text) -> gpui::Div {
    div()
        .w(px(440.))
        .p(t.space.s6)
        .rounded(t.radius.lg)
        .bg(t.colors.bg_primary)
        .border_1()
        .border_color(t.colors.border)
        .child(
            div()
                .mb(t.space.s3)
                .text_size(t.text.xl)
                .font_weight(FontWeight::BOLD)
                .text_color(t.colors.header_primary)
                .child(title.resolve()),
        )
}

/// A muted line of help.
pub(super) fn help(t: &ThemeTokens, text: Text) -> gpui::Div {
    div()
        .mb(t.space.s2)
        .text_size(t.text.sm)
        .text_color(t.colors.text_muted)
        .child(text.resolve())
}

/// The refusal line, under the field.
pub(super) fn error_line(t: &ThemeTokens, id: &'static str, text: Text) -> gpui::Div {
    div()
        .debug_selector(move || id.into())
        .mt(t.space.s2)
        .text_size(t.text.sm)
        .text_color(t.colors.text_danger)
        .child(text.resolve())
}

/// Cancel and the main button, right-aligned.
pub(super) fn buttons(
    t: &ThemeTokens,
    id: &'static str,
    confirm: Text,
    enabled: bool,
    busy: bool,
    on_cancel: impl Fn(&mut Window, &mut App) + 'static,
    on_confirm: impl Fn(&mut Window, &mut App) + 'static,
) -> gpui::Div {
    let (cancel_id, confirm_id) = (format!("{id}-cancel"), format!("{id}-confirm"));
    let (cancel_sel, confirm_sel) = (cancel_id.clone(), confirm_id.clone());
    div()
        .mt(t.space.s5)
        .flex()
        .justify_end()
        .gap(t.space.s2)
        .child(
            div().debug_selector(move || cancel_sel.clone()).child(
                Button::new(
                    SharedString::from(cancel_id),
                    ButtonKind::Secondary,
                    Text::new(Key::Cancel),
                )
                .on_click(on_cancel),
            ),
        )
        .child(
            div().debug_selector(move || confirm_sel.clone()).child(
                Button::new(SharedString::from(confirm_id), ButtonKind::Primary, confirm)
                    .disabled(!enabled || busy)
                    .loading(busy)
                    .on_click(on_confirm),
            ),
        )
}

// ---- rename ------------------------------------------------------------

/// "Rename Group": one line of at most 100 characters; empty clears the
/// name, and the group is then listed by its members again.
pub(crate) struct RenameDialog {
    shell: WeakEntity<ServerShell>,
    chat: Rc<dyn ChatActions>,
    host: WeakEntity<OverlayHost>,
    window: AnyWindowHandle,
    back: Option<FocusHandle>,
    session: SessionId,
    channel: ChannelId,
    field: TextField,
    error: Option<Text>,
    busy: bool,
    _field_events: gpui::Subscription,
}

impl RenameDialog {
    /// Opens the dialog over `shell`'s overlay for the group `channel`,
    /// showing its current name.
    pub(crate) fn open(
        shell: &ServerShell,
        shell_weak: WeakEntity<ServerShell>,
        session: SessionId,
        channel: ChannelId,
        name: &str,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<Self> {
        let (chat, host) = (Rc::clone(&shell.chat), shell.overlay.clone());
        let field = TextField::new(Text::new(Key::DmGroupNamePlaceholder), false, window, cx);
        field.set_value(name.to_owned(), window, cx);
        let handle = window.window_handle();
        let dialog = cx.new(|cx| {
            let sub = field.subscribe(window, cx, |this: &mut Self, ev, window, cx| {
                match ev {
                    FieldEvent::Submit => this.submit(window, cx),
                    // Typing clears a refusal, as editing the field does.
                    FieldEvent::Changed => {
                        if this.error.take().is_some() {
                            cx.notify();
                        }
                    }
                }
            });
            Self {
                shell: shell_weak,
                chat,
                host: host.downgrade(),
                window: handle,
                back: None,
                session,
                channel,
                field,
                error: None,
                busy: false,
                _field_events: sub,
            }
        });
        let back = present(&host, &dialog, window, cx);
        dialog.update(cx, |d, cx| {
            d.back = back;
            d.field.focus(window, cx);
        });
        dialog
    }

    /// The text in the field (tests).
    pub(crate) fn value(&self, cx: &App) -> SharedString {
        self.field.value(cx)
    }

    /// Whether the dialog shows a refusal (tests).
    pub(crate) fn error(&self) -> Option<SharedString> {
        self.error.as_ref().map(Text::resolve)
    }

    /// Whether the field has the focus (tests).
    pub(crate) fn field_focused(&self, window: &Window, cx: &App) -> bool {
        self.field.is_focused(window, cx)
    }

    /// Enter or Save: checks the name, then asks the client.
    fn submit(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let name = collapse_spaces(&self.field.value(cx));
        if name.chars().count() > MAX_GROUP_NAME_CHARS {
            self.error = Some(
                Text::new(Key::LimitGroupNameTooLong).arg("max", MAX_GROUP_NAME_CHARS.to_string()),
            );
            cx.notify();
            return;
        }
        // The group may have closed under the dialog: send nothing.
        let (session, channel) = (self.session, self.channel);
        let there = self
            .shell
            .update(cx, |s, cx| s.group_is_open(session, channel, cx))
            .unwrap_or(false);
        if !there {
            close_later(&self.host, self.window, self.back.clone(), cx);
            return;
        }
        self.busy = true;
        self.error = None;
        cx.notify();
        let me = cx.entity().downgrade();
        self.chat.dm_action(
            session,
            DmAction::Rename { channel, name },
            Box::new(move |result, cx| {
                drop(me.update(cx, |d, cx| d.answered(result, cx)));
            }),
            cx,
        );
    }

    /// The client's answer: close on success, else show the refusal in
    /// place and keep the typed name.
    fn answered(&mut self, result: Result<(), owncord_client::DmError>, cx: &mut Context<Self>) {
        self.busy = false;
        match result {
            Ok(()) => close_later(&self.host, self.window, self.back.clone(), cx),
            Err(e) => {
                self.error = Some(Text::new(group_error(e, super::group_dm::Op::Rename)));
                cx.notify();
            }
        }
    }
}

impl Render for RenameDialog {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *Theme::of(cx);
        let (cancel, save) = (cx.entity().downgrade(), cx.entity().downgrade());
        let host = self.host.clone();
        let (window, back) = (self.window, self.back.clone());
        frame(&t, Text::new(Key::DmRenameGroup))
            .child(help(&t, Text::new(Key::DmRenameHint)))
            .child(
                div()
                    .debug_selector(|| "group-rename-field".into())
                    .child(self.field.render("group-rename-input".into())),
            )
            .child(
                div()
                    .mt(t.space.s1)
                    .text_size(t.text.xs)
                    .text_color(t.colors.text_muted)
                    .child(
                        Text::new(Key::LimitLineHint)
                            .arg("max", MAX_GROUP_NAME_CHARS.to_string())
                            .resolve(),
                    ),
            )
            .when_some(self.error.clone(), |d, e| {
                d.child(error_line(&t, "group-rename-error", e))
            })
            .child(buttons(
                &t,
                "group-rename",
                Text::new(Key::DmRenameSave),
                true,
                self.busy,
                move |_, cx| {
                    drop(cancel.update(cx, |_, cx| close_later(&host, window, back.clone(), cx)));
                },
                move |window, cx| {
                    drop(save.update(cx, |d, cx| d.submit(window, cx)));
                },
            ))
    }
}

// ---- add people --------------------------------------------------------

/// One person the picker lists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Candidate {
    pub(crate) user: UserId,
    pub(crate) name: SharedString,
    pub(crate) status: UserStatus,
}

/// The server's members who may be added to the group `view` describes
/// (everyone but its members), reachable people first, then by name, whose
/// name holds `query` (case ignored).
pub(crate) fn candidates(
    m: &ViewModels,
    view: &GroupView,
    query: &str,
    cx: &App,
) -> Vec<Candidate> {
    candidates_in(
        m,
        view.session,
        |user| view.members.iter().any(|g| g.user == user),
        query,
        cx,
    )
}

/// The members of `session` that `skip` does not name, reachable people
/// first, then by name, whose name holds `query` (case ignored). Nobody
/// while the member list belongs to another session. The one source of the
/// pickers' rows: Add People skips the group's members, the new message
/// picker skips the viewer.
pub(crate) fn candidates_in(
    m: &ViewModels,
    session: SessionId,
    skip: impl Fn(UserId) -> bool,
    query: &str,
    cx: &App,
) -> Vec<Candidate> {
    let members = m.members.read(cx);
    if members.session() != Some(session) {
        return Vec::new();
    }
    let query = query.trim().to_lowercase();
    let mut out: Vec<Candidate> = members
        .members()
        .iter()
        .filter(|x| !skip(x.user))
        .filter(|x| query.is_empty() || x.name.to_lowercase().contains(&query))
        .map(|x| Candidate {
            user: x.user,
            name: SharedString::from(x.name.to_string()),
            status: x.status(),
        })
        .collect();
    let away = |c: &Candidate| matches!(c.status, UserStatus::Offline | UserStatus::Invisible);
    out.sort_by_cached_key(|c| (away(c), c.name.to_lowercase(), c.user.get()));
    out
}

/// "Add People": search, pick several, Add. At most as many as still fit
/// in the group.
pub(crate) struct AddPeopleDialog {
    chat: Rc<dyn ChatActions>,
    models: Entity<ViewModels>,
    host: WeakEntity<OverlayHost>,
    window: AnyWindowHandle,
    back: Option<FocusHandle>,
    session: SessionId,
    channel: ChannelId,
    search: TextField,
    picked: Vec<UserId>,
    error: Option<Text>,
    busy: bool,
    _subscriptions: Vec<gpui::Subscription>,
}

impl AddPeopleDialog {
    /// Opens the picker over `shell`'s overlay for the group `channel`.
    pub(crate) fn open(
        shell: &ServerShell,
        session: SessionId,
        channel: ChannelId,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<Self> {
        let (chat, host, models) = (
            Rc::clone(&shell.chat),
            shell.overlay.clone(),
            shell.models.clone(),
        );
        let search = TextField::new(Text::new(Key::PickerSearch), false, window, cx);
        let handle = window.window_handle();
        let dialog = cx.new(|cx| {
            let typing = search.subscribe(window, cx, |_: &mut Self, ev, _, cx| {
                if ev == FieldEvent::Changed {
                    cx.notify();
                }
            });
            // Who is online and who is in the group move under the picker.
            let (members, direct) = {
                let m = models.read(cx);
                (m.members.clone(), m.direct.clone())
            };
            let subs = vec![
                typing,
                cx.observe(&members, |_, _, cx| cx.notify()),
                cx.observe(&direct, |_, _, cx| cx.notify()),
            ];
            Self {
                chat,
                models,
                host: host.downgrade(),
                window: handle,
                back: None,
                session,
                channel,
                search,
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

    /// The people listed now, in order (tests).
    pub(crate) fn listed(&self, cx: &App) -> Vec<String> {
        let m = self.models.read(cx);
        group_view(m, self.session, self.channel, cx)
            .map(|v| candidates(m, &v, &self.search.value(cx), cx))
            .unwrap_or_default()
            .into_iter()
            .map(|c| c.name.to_string())
            .collect()
    }

    /// The people picked so far (tests).
    pub(crate) fn picked(&self) -> &[UserId] {
        &self.picked
    }

    /// Whether the dialog shows a refusal (tests).
    pub(crate) fn error(&self) -> Option<SharedString> {
        self.error.as_ref().map(Text::resolve)
    }

    fn toggle(&mut self, user: UserId, slots: usize, cx: &mut Context<Self>) {
        if let Some(at) = self.picked.iter().position(|u| *u == user) {
            self.picked.remove(at);
        } else if self.picked.len() < slots {
            self.picked.push(user);
        } else {
            return;
        }
        self.error = None;
        cx.notify();
    }

    /// Add: checks the group again, then asks the client.
    fn submit(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let (session, channel) = (self.session, self.channel);
        let view = group_view(self.models.read(cx), session, channel, cx);
        let Some(view) = view.filter(|v| v.can_add) else {
            self.error = Some(Text::new(Key::GroupErrGeneric));
            cx.notify();
            return;
        };
        // The group may have changed while the picker was open: whoever
        // joined since is not added twice, and what no longer fits is a
        // full group.
        let users: Vec<UserId> = self
            .picked
            .iter()
            .copied()
            .filter(|u| !view.members.iter().any(|g| g.user == *u))
            .collect();
        if users.is_empty() {
            close_later(&self.host, self.window, self.back.clone(), cx);
            return;
        }
        if users.len() > view.slots_left {
            self.error = Some(Text::new(Key::GroupErrFull));
            cx.notify();
            return;
        }
        self.busy = true;
        self.error = None;
        cx.notify();
        let me = cx.entity().downgrade();
        self.chat.dm_action(
            session,
            DmAction::AddMembers { channel, users },
            Box::new(move |result, cx| {
                drop(me.update(cx, |d, cx| d.answered(result, cx)));
            }),
            cx,
        );
    }

    fn answered(&mut self, result: Result<(), owncord_client::DmError>, cx: &mut Context<Self>) {
        self.busy = false;
        match result {
            Ok(()) => close_later(&self.host, self.window, self.back.clone(), cx),
            Err(e) => {
                self.error = Some(Text::new(group_error(e, super::group_dm::Op::Add)));
                cx.notify();
            }
        }
    }
}

impl Render for AddPeopleDialog {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let m = self.models.read(cx);
        let view = group_view(m, self.session, self.channel, cx);
        // Someone picked who joined meanwhile has no row to unpick: drop
        // them, so they hold no slot.
        if let Some(v) = &view {
            self.picked
                .retain(|u| !v.members.iter().any(|g| g.user == *u));
        }
        let slots = view.as_ref().map_or(0, |v| v.slots_left);
        let list = view
            .as_ref()
            .map(|v| candidates(m, v, &self.search.value(cx), cx))
            .unwrap_or_default();
        let me = cx.entity().downgrade();
        let rows: Vec<_> = list
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let (user, on) = (p.user, self.picked.contains(&p.user));
                let dialog = me.clone();
                div()
                    .id(("group-pick", i))
                    .debug_selector(move || format!("group-pick-{i}"))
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
                        drop(dialog.update(cx, |d, cx| d.toggle(user, slots, cx)));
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
                                .debug_selector(move || format!("group-picked-{i}"))
                                .flex_none()
                                .text_color(c.accent_text)
                                .child(icon(IconName::Check).size(px(16.))),
                        )
                    })
                    .into_any_element()
            })
            .collect();
        let empty = rows.is_empty();
        let (cancel, add) = (me.clone(), me);
        let (host, window, back) = (self.host.clone(), self.window, self.back.clone());
        frame(&t, Text::new(Key::PickerAddTitle))
            .child(help(
                &t,
                Text::new(Key::PickerAddHint).arg("max", slots.to_string()),
            ))
            .child(
                div()
                    .debug_selector(|| "group-pick-search".into())
                    .child(self.search.render("group-pick-search-input".into())),
            )
            .child(
                div()
                    .id("group-pick-list")
                    .debug_selector(|| "group-pick-list".into())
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
                                .debug_selector(|| "group-pick-empty".into())
                                .p(t.space.s3)
                                .text_size(t.text.md)
                                .text_color(c.text_muted)
                                .child(Text::new(Key::PickerNoMatches).resolve()),
                        )
                    }),
            )
            .when_some(self.error.clone(), |d, e| {
                d.child(error_line(&t, "group-pick-error", e))
            })
            .child(buttons(
                &t,
                "group-pick",
                Text::new(Key::PickerAdd),
                !self.picked.is_empty(),
                self.busy,
                move |_, cx| {
                    drop(cancel.update(cx, |_, cx| close_later(&host, window, back.clone(), cx)));
                },
                move |_, cx| {
                    drop(add.update(cx, |d, cx| d.submit(cx)));
                },
            ))
    }
}
