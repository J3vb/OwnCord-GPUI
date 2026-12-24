//! The saved-server dialogs of the sign-in screen (`docs/design.md` UI-01):
//! Add Server, Edit Server and the remove confirmation. Texts come from the current
//! client (J3vb/OwnCord `Client/src/i18n/connect.ts`, `servers.*`).

use gpui::{
    AnyElement, App, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, WeakEntity,
    Window, div, prelude::FluentBuilder as _, px,
};
use owncord_client::platform::server_key_of;
use owncord_client::{ProfileError, SavedServer};
use owncord_ui::dialog::{card, title};
use owncord_ui::{Button, ButtonKind, FieldEvent, Key, Text, TextField, Theme};

use crate::view::ConnectView;

pub(crate) fn label(key: Key, cx: &App) -> impl IntoElement + use<> {
    let t = Theme::of(cx);
    div()
        .mt(t.space.s3)
        .mb(px(6.))
        .text_size(t.text.xs)
        .font_weight(FontWeight::BOLD)
        .text_color(t.colors.text_muted)
        .child(Text::new(key).resolve().to_uppercase())
}

/// A dialog with a form longer than a small window may show: the title and
/// the buttons stay, the fields between them scroll.
pub(crate) fn frame(
    heading: Key,
    body: Vec<AnyElement>,
    buttons: gpui::Div,
    window: &Window,
    cx: &App,
) -> AnyElement {
    let t = Theme::of(cx);
    card(t)
        .max_h(window.viewport_size().height - px(48.))
        .flex()
        .flex_col()
        .child(title(t, Text::new(heading)))
        .child(
            div()
                .id("dialog-body")
                // Room for a focused field's ring, which the scroll area
                // would cut off.
                .mx(px(-4.))
                .px(px(4.))
                .pb(px(4.))
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .children(body),
        )
        .child(buttons)
        .into_any_element()
}

/// The row of buttons under a dialog.
pub(crate) fn footer(cx: &App) -> gpui::Div {
    let t = Theme::of(cx);
    div()
        .flex_none()
        .mt(t.space.s5)
        .flex()
        .justify_end()
        .gap(t.space.s2)
}

/// The lines of an error under a dialog's fields.
pub(crate) fn error_text(lines: Vec<SharedString>, cx: &App) -> Option<AnyElement> {
    if lines.is_empty() {
        return None;
    }
    let t = Theme::of(cx);
    Some(
        div()
            .debug_selector(|| "dialog-error".into())
            .mt(t.space.s3)
            .flex()
            .flex_col()
            .gap(t.space.s1)
            .text_size(t.text.sm)
            .text_color(t.colors.text_danger)
            .children(lines)
            .into_any_element(),
    )
}

/// The text for a refused add.
pub fn add_error_text(e: ProfileError) -> Key {
    match e {
        ProfileError::Duplicate => Key::ServersAddDuplicate,
        ProfileError::Full => Key::ServersAddFull,
        _ => Key::ServersAddInvalidHost,
    }
}

/// The Add Server and Edit Server dialog: a name and an address.
pub struct ServerDialog {
    screen: WeakEntity<ConnectView>,
    /// The key of the server it edits; `None` adds one.
    edits: Option<String>,
    name: TextField,
    address: TextField,
    error: Option<Key>,
    _subscriptions: Vec<Subscription>,
}

impl ServerDialog {
    /// A dialog answering to `screen`, filled with the server it `edits`.
    pub fn new(
        screen: WeakEntity<ConnectView>,
        edits: Option<&SavedServer>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let name = TextField::new(Text::new(Key::ServersAddNamePlaceholder), false, window, cx);
        let address = TextField::new(Text::new(Key::HostPlaceholder), false, window, cx)
            .sensitive(window, cx);
        if let Some(server) = edits {
            let given = server.given_name().unwrap_or_default().to_owned();
            name.set_value(given, window, cx);
            address.set_value(server.address.clone(), window, cx);
        }
        let on_enter = |this: &mut Self, ev, window: &mut Window, cx: &mut Context<Self>| match ev {
            FieldEvent::Submit => this.submit(window, cx),
            // The line about another address comes and goes.
            FieldEvent::Changed => cx.notify(),
        };
        let subs = vec![
            name.subscribe(window, cx, on_enter),
            address.subscribe(window, cx, on_enter),
        ];
        Self {
            screen,
            edits: edits.map(|s| s.key.clone()),
            name,
            address,
            error: None,
            _subscriptions: subs,
        }
    }

    /// The name field.
    pub fn name_field(&self) -> TextField {
        self.name.clone()
    }

    /// The error shown, if any (tests).
    pub fn error(&self) -> Option<Key> {
        self.error
    }

    /// Fills both fields (tests).
    pub fn fill(&self, name: &str, address: &str, window: &mut Window, cx: &mut App) {
        self.name.set_value(name.to_owned(), window, cx);
        self.address.set_value(address.to_owned(), window, cx);
    }

    /// Whether the address is of another server than the one edited.
    fn moves(&self, cx: &App) -> bool {
        let now = server_key_of(&self.address.value(cx));
        matches!((&self.edits, now), (Some(old), Some(now)) if now.as_str() != old)
    }

    /// Saves the server; a refusal shows its reason and keeps the dialog.
    pub fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (name, address) = (self.name.value(cx), self.address.value(cx));
        let Some(screen) = self.screen.upgrade() else {
            return;
        };
        let edits = self.edits.as_deref();
        let saved = screen.update(cx, |v, cx| match edits {
            Some(key) => v.edit_server(key, &name, &address, window, cx),
            None => v.add_server(&name, &address, window, cx),
        });
        if let Err(e) = saved {
            self.error = Some(add_error_text(e));
            cx.notify();
        }
    }

    fn cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let screen = self.screen.clone();
        window.defer(cx, move |window, cx| {
            screen.update(cx, |v, cx| v.close_dialog(window, cx)).ok();
        });
    }
}

impl Render for ServerDialog {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *Theme::of(cx);
        let (me, me2) = (cx.entity().downgrade(), cx.entity().downgrade());
        let (heading, save) = match self.edits {
            Some(_) => (Key::ServersEdit, Key::ServersEditSave),
            None => (Key::ServersAdd, Key::ServersAdd),
        };
        card(&t)
            .child(title(&t, Text::new(heading)))
            .child(label(Key::ServersAddNameLabel, cx))
            .child(self.name.render("add-server-name".into()))
            .child(label(Key::ServersAddHostLabel, cx))
            .child(self.address.render("add-server-address".into()))
            .when(self.moves(cx), |d| {
                d.child(
                    div()
                        .debug_selector(|| "server-moves".into())
                        .mt(t.space.s2)
                        .text_size(t.text.sm)
                        .text_color(t.colors.text_warning)
                        .child(Text::new(Key::ServersEditMoved).resolve()),
                )
            })
            .when_some(self.error, |d, key| {
                d.child(
                    div()
                        .mt(t.space.s2)
                        .text_size(t.text.sm)
                        .text_color(t.colors.text_danger)
                        .child(Text::new(key).resolve()),
                )
            })
            .child(
                div()
                    .mt(t.space.s5)
                    .flex()
                    .justify_end()
                    .gap(t.space.s2)
                    .child(
                        Button::new(
                            "add-server-cancel",
                            ButtonKind::Secondary,
                            Text::new(Key::Cancel),
                        )
                        .on_click(move |window, cx| {
                            me.update(cx, |d, cx| d.cancel(window, cx)).ok();
                        }),
                    )
                    .child(
                        Button::new("add-server-submit", ButtonKind::Primary, Text::new(save))
                            .on_click(move |window, cx| {
                                me2.update(cx, |d, cx| d.submit(window, cx)).ok();
                            }),
                    ),
            )
    }
}

/// Asks before a saved server leaves the list.
pub struct RemoveServerDialog {
    screen: WeakEntity<ConnectView>,
    key: String,
    name: SharedString,
}

impl RemoveServerDialog {
    /// Asks about the server `key`, shown as `name`.
    pub fn new(screen: WeakEntity<ConnectView>, key: String, name: SharedString) -> Self {
        Self { screen, key, name }
    }

    /// Removes the server.
    pub fn confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (screen, key) = (self.screen.clone(), self.key.clone());
        window.defer(cx, move |window, cx| {
            screen
                .update(cx, |v, cx| v.remove_server(&key, window, cx))
                .ok();
        });
    }

    fn cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let screen = self.screen.clone();
        window.defer(cx, move |window, cx| {
            screen.update(cx, |v, cx| v.close_dialog(window, cx)).ok();
        });
    }
}

impl Render for RemoveServerDialog {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *Theme::of(cx);
        let (me, me2) = (cx.entity().downgrade(), cx.entity().downgrade());
        let name = owncord_ui::streamer::server_text(&self.key, &self.name, cx);
        let body = Text::new(Key::ServersRemoveBody).arg("name", name);
        card(&t)
            .child(title(&t, Text::new(Key::ServersRemoveTitle)))
            .child(
                div()
                    .text_size(t.text.sm)
                    .text_color(t.colors.text_muted)
                    .child(body.resolve()),
            )
            .child(
                div()
                    .mt(t.space.s5)
                    .flex()
                    .justify_end()
                    .gap(t.space.s2)
                    .child(
                        Button::new(
                            "remove-server-cancel",
                            ButtonKind::Secondary,
                            Text::new(Key::Cancel),
                        )
                        .on_click(move |window, cx| {
                            me.update(cx, |d, cx| d.cancel(window, cx)).ok();
                        }),
                    )
                    .child(
                        Button::new(
                            "remove-server-confirm",
                            ButtonKind::Danger,
                            Text::new(Key::ServersRemoveConfirm),
                        )
                        .on_click(move |window, cx| {
                            me2.update(cx, |d, cx| d.confirm(window, cx)).ok();
                        }),
                    ),
            )
    }
}
