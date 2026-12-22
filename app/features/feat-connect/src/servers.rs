//! The saved-server dialogs of the sign-in screen (`docs/design.md` UI-01):
//! Add Server and the remove confirmation. Texts come from the current
//! client (J3vb/OwnCord `Client/src/i18n/connect.ts`, `servers.*`).

use gpui::{
    AnyElement, App, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, WeakEntity,
    Window, div, prelude::FluentBuilder as _, px,
};
use owncord_client::ProfileError;
use owncord_ui::{Button, ButtonKind, FieldEvent, Key, Text, TextField, Theme};

use crate::view::ConnectView;

fn card(cx: &App) -> gpui::Div {
    let t = Theme::of(cx);
    div()
        .w(px(440.))
        .p(t.space.s6)
        .rounded(t.radius.lg)
        .bg(t.colors.bg_primary)
        .border_1()
        .border_color(t.colors.border)
}

fn title(key: Key, cx: &App) -> impl IntoElement + use<> {
    let t = Theme::of(cx);
    div()
        .mb(t.space.s3)
        .text_size(t.text.xl)
        .font_weight(FontWeight::BOLD)
        .text_color(t.colors.header_primary)
        .child(Text::new(key).resolve())
}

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
    card(cx)
        .max_h(window.viewport_size().height - px(48.))
        .flex()
        .flex_col()
        .child(title(heading, cx))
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

/// The Add Server dialog: a name and an address.
pub struct AddServerDialog {
    screen: WeakEntity<ConnectView>,
    name: TextField,
    address: TextField,
    error: Option<Key>,
    _subscriptions: Vec<Subscription>,
}

impl AddServerDialog {
    /// A dialog answering to `screen`, focus on the name.
    pub fn new(
        screen: WeakEntity<ConnectView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let name = TextField::new(Text::new(Key::ServersAddNamePlaceholder), false, window, cx);
        let address = TextField::new(Text::new(Key::HostPlaceholder), false, window, cx);
        let on_enter = |this: &mut Self, ev, window: &mut Window, cx: &mut Context<Self>| {
            if ev == FieldEvent::Submit {
                this.submit(window, cx);
            }
        };
        let subs = vec![
            name.subscribe(window, cx, on_enter),
            address.subscribe(window, cx, on_enter),
        ];
        Self {
            screen,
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

    /// Adds the server; a refusal shows its reason and keeps the dialog.
    pub fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (name, address) = (self.name.value(cx), self.address.value(cx));
        let Some(screen) = self.screen.upgrade() else {
            return;
        };
        let added = screen.update(cx, |v, cx| v.add_server(&name, &address, window, cx));
        if let Err(e) = added {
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

impl Render for AddServerDialog {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *Theme::of(cx);
        let (me, me2) = (cx.entity().downgrade(), cx.entity().downgrade());
        card(cx)
            .child(title(Key::ServersAdd, cx))
            .child(label(Key::ServersAddNameLabel, cx))
            .child(self.name.render("add-server-name".into()))
            .child(label(Key::ServersAddHostLabel, cx))
            .child(self.address.render("add-server-address".into()))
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
                        Button::new(
                            "add-server-submit",
                            ButtonKind::Primary,
                            Text::new(Key::ServersAdd),
                        )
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
        let body = Text::new(Key::ServersRemoveBody).arg("name", self.name.clone());
        card(cx)
            .child(title(Key::ServersRemoveTitle, cx))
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
