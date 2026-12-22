//! The two group DM dialogs that take input (D-133): "Rename Group" (one
//! text line) and "Add People" (a search box and a pick list). Both show a
//! refusal in place and keep what was typed or picked; both are overlays of
//! the shell, so Escape and a click on the scrim close them.

use std::rc::Rc;

use gpui::{
    AnyWindowHandle, App, AppContext as _, Context, Entity, FocusHandle, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString, Styled as _,
    WeakEntity, Window, div, prelude::FluentBuilder as _, px,
};
use owncord_client::types::{ChannelId, SessionId, UserId};
use owncord_ui::{
    Button, ButtonKind, FieldEvent, Key, OverlayHost, Text, TextField, Theme, ThemeTokens,
};
use owncord_viewmodel::ViewModels;

use super::group_dm::{MAX_GROUP_NAME_CHARS, collapse_spaces, group_error, group_view};
use super::people_pick::{PeoplePick, PickEvent, candidates};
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
    people: Entity<PeoplePick>,
    error: Option<Text>,
    busy: bool,
    _people_events: gpui::Subscription,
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
        // Everyone but the group's members, as many as still fit.
        let people = {
            let of = models.clone();
            PeoplePick::new(
                "group",
                &models,
                move |cx| {
                    let m = of.read(cx);
                    let Some(view) = group_view(m, session, channel, cx) else {
                        return (Vec::new(), 0);
                    };
                    let skip = |u| view.members.iter().any(|g| g.user == u);
                    (candidates(m, session, skip, cx), view.slots_left)
                },
                window,
                cx,
            )
        };
        let handle = window.window_handle();
        let dialog = cx.new(|cx| {
            let events = cx.subscribe(&people, |this: &mut Self, _, ev, cx| match ev {
                PickEvent::Picked => {
                    this.error = None;
                    cx.notify();
                }
                PickEvent::Submit => this.submit(cx),
            });
            Self {
                chat,
                models,
                host: host.downgrade(),
                window: handle,
                back: None,
                session,
                channel,
                people,
                error: None,
                busy: false,
                _people_events: events,
            }
        });
        let back = present(&host, &dialog, window, cx);
        dialog.update(cx, |d, cx| {
            d.back = back;
            d.people.read(cx).search().focus(window, cx);
        });
        dialog
    }

    /// The people listed now, in order (tests).
    pub(crate) fn listed(&self, cx: &App) -> Vec<String> {
        let list = self.people.read(cx).listed(cx);
        list.into_iter().map(|c| c.name.to_string()).collect()
    }

    /// The people picked so far (tests).
    pub(crate) fn picked(&self, cx: &App) -> Vec<UserId> {
        self.people.read(cx).picked(cx)
    }

    /// Whether the dialog shows a refusal (tests).
    pub(crate) fn error(&self) -> Option<SharedString> {
        self.error.as_ref().map(Text::resolve)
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
        let users = self.people.read(cx).picked(cx);
        if users.is_empty() {
            close_later(&self.host, self.window, self.back.clone(), cx);
            return;
        }
        if users.len() > view.slots_left {
            self.error = Some(Text::new(Key::GroupErrFull));
            cx.notify();
            return;
        }
        self.set_busy(true, cx);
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

    fn set_busy(&mut self, busy: bool, cx: &mut Context<Self>) {
        self.busy = busy;
        self.people.update(cx, |p, cx| p.set_locked(busy, cx));
    }

    fn answered(&mut self, result: Result<(), owncord_client::DmError>, cx: &mut Context<Self>) {
        self.set_busy(false, cx);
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
        let slots = group_view(self.models.read(cx), self.session, self.channel, cx)
            .map_or(0, |v| v.slots_left);
        let any = !self.people.read(cx).picked(cx).is_empty();
        let me = cx.entity().downgrade();
        let (cancel, add) = (me.clone(), me);
        let (host, window, back) = (self.host.clone(), self.window, self.back.clone());
        frame(&t, Text::new(Key::PickerAddTitle))
            .child(help(
                &t,
                Text::new(Key::PickerAddHint).arg("max", slots.to_string()),
            ))
            .child(self.people.clone())
            .when_some(self.error.clone(), |d, e| {
                d.child(error_line(&t, "group-pick-error", e))
            })
            .child(buttons(
                &t,
                "group-pick",
                Text::new(Key::PickerAdd),
                any,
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
