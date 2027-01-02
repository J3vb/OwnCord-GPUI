//! What the server tabs offer besides opening a server: the + button's menu
//! with the "Join with an invite link" dialog (`docs/design/UI-47.md`),
//! the menu of a right click on a tab (UI-49), and the menu under the
//! server's name (UI-48). The texts are the current
//! client's (J3vb/OwnCord `Client/src/i18n/`).

use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyWindowHandle, App, AppContext as _, ClipboardItem, Context, Entity, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString, Styled as _,
    WeakEntity, Window, div, prelude::FluentBuilder as _,
};
use owncord_client::platform::deep_link::invite_input;
use owncord_client::types::SessionId;
use owncord_ui::chrome::TopBarControl as _;
use owncord_ui::kit::IconName;
use owncord_ui::{
    Button, ButtonKind, ConfirmDialog, FieldEvent, Key, MenuItem, OverlayHost, Question, Text,
    TextField, Theme, Toast, ToastKind, UserText, ask_remove_server, streamer,
};
use owncord_viewmodel::{ComeBack, OnConnect, Right, SettingsTab, ViewModels};

use super::server_folders::place_rows;
use super::server_tree::open_admin_panel;
use super::shell::ServerShell;
use crate::ChatActions;
use owncord_ui::dialog::{buttons, close_later, error_line, frame, present};

/// Shows the sign-in screen for `to`.
fn go_to_connect(models: &Entity<ViewModels>, to: OnConnect, cx: &mut App) {
    let navigator = models.read(cx).navigator.clone();
    navigator.update(cx, |n, cx| {
        n.go_to_connect(to);
        cx.notify();
    });
}

/// The rows of the + menu: the saved servers without a tab, then the two
/// ways to a new one.
pub(super) fn add_items(
    models: &Entity<ViewModels>,
    chat: &Rc<dyn ChatActions>,
    shell: &WeakEntity<ServerShell>,
    cx: &App,
) -> Vec<MenuItem> {
    let saved = chat.saved_servers();
    let mut items: Vec<MenuItem> = saved
        .into_iter()
        .filter(|s| models.read(cx).session_of(&s.key, cx).is_none())
        .map(|s| {
            let name = streamer::server_text(&s.key, s.shown_name(), cx);
            let (models, server) = (models.clone(), Arc::<str>::from(s.key));
            MenuItem::user(UserText(name), move |_, cx| {
                let server = Arc::clone(&server);
                let to = OnConnect::SignIn(ComeBack { server, user: None });
                go_to_connect(&models, to, cx);
            })
            .icon(IconName::Server)
        })
        .collect();
    if !items.is_empty() {
        items.push(MenuItem::separator());
    }
    let (models, shell) = (models.clone(), shell.clone());
    items.push(
        MenuItem::new(Text::new(Key::AddMenuAdd), move |_, cx| {
            go_to_connect(&models, OnConnect::AddServer, cx);
        })
        .icon(IconName::Plus),
    );
    items.push(
        MenuItem::new(Text::new(Key::AddMenuJoin), move |window, cx| {
            shell
                .update(cx, |s, cx| JoinDialog::open(s, window, cx))
                .ok();
        })
        .icon(IconName::Link),
    );
    items
}

/// The + button after the server tabs.
pub(super) fn add_button(
    shell: &ServerShell,
    cx: &mut Context<ServerShell>,
) -> impl IntoElement + use<> {
    let (models, chat) = (shell.models.clone(), Rc::clone(&shell.chat));
    let me = cx.entity().downgrade();
    div()
        .debug_selector(|| "server-add".into())
        .top_bar_control()
        .flex_none()
        .child(
            Button::tool(
                "server-add",
                IconName::Plus,
                Text::new(Key::AddMenu),
                (26., 16.),
                cx,
            )
            .outlined(true, cx)
            .with_menu_from(move |cx| add_items(&models, &chat, &me, cx)),
        )
}

/// The rows of the menu under the server's name (UI-48), as the current
/// client's (`Client/src/pages/main-page/ServerMenu.ts`) for what this
/// client can do.
pub(super) fn server_items(
    models: &Entity<ViewModels>,
    shell: &WeakEntity<ServerShell>,
    session: SessionId,
    cx: &App,
) -> Vec<MenuItem> {
    let unread = models
        .read(cx)
        .servers
        .read(cx)
        .entry(session)
        .is_some_and(|e| e.unread || e.mentions > 0);
    let mut items = Vec::new();
    if unread {
        let shell = shell.clone();
        items.push(
            MenuItem::new(Text::new(Key::ServerMarkRead), move |_, cx| {
                shell
                    .update(cx, |s, cx| s.chat.mark_server_read(session, cx))
                    .ok();
            })
            .icon(IconName::CheckCheck),
        );
    }
    let navigator = models.read(cx).navigator.clone();
    items.push(
        MenuItem::new(Text::new(Key::ServerNotifications), move |_, cx| {
            navigator.update(cx, |n, cx| {
                if n.open_settings(SettingsTab::Notifications) {
                    cx.notify();
                }
            });
        })
        .icon(IconName::Bell),
    );
    let layout = models.read(cx).layout.clone();
    let hidden = layout.read(cx).hide_muted();
    items.push(
        MenuItem::new(Text::new(Key::ServerHideMuted), move |_, cx| {
            layout.update(cx, |l, cx| {
                if l.set_hide_muted(!hidden) {
                    cx.notify();
                }
            });
        })
        .icon(IconName::EyeOff)
        .checked(hidden),
    );
    let source = shell.upgrade().map(|s| s.read(cx).menu_source(session));
    if let Some(invite) = source.and_then(|s| s.invite_item(cx)) {
        items.push(MenuItem::separator());
        items.push(invite);
    }
    let rights = models.read(cx).rights(session, cx);
    if rights.has(Right::MANAGE_CHANNELS)
        && let Some(shell) = shell.upgrade()
    {
        let source = shell.read(cx).menu_source(session);
        items.push(MenuItem::separator());
        items.push(source.create_channel_item(None));
        items.push(source.create_category_item());
    }
    if rights.has(Right::VIEW_AUDIT_LOG) {
        items.push(MenuItem::separator());
        let models = models.clone();
        items.push(
            MenuItem::new(Text::new(Key::ServerSettings), move |_, cx| {
                open_admin_panel(&models, session, None, cx);
            })
            .icon(IconName::Settings)
            .opens_browser(),
        );
    }
    items
}

/// The rows of a right click on the tab of `session`; none once it is gone.
pub(super) fn tab_items(
    models: &Entity<ViewModels>,
    chat: &Rc<dyn ChatActions>,
    shell: &WeakEntity<ServerShell>,
    session: SessionId,
    cx: &App,
) -> Vec<MenuItem> {
    let Some(entry) = models.read(cx).servers.read(cx).entry(session).cloned() else {
        return Vec::new();
    };
    let key = Arc::clone(&entry.key);
    let row =
        |key: Key,
         icon: IconName,
         act: fn(&mut ServerShell, SessionId, &mut Window, &mut Context<ServerShell>)| {
            let shell = shell.clone();
            MenuItem::new(Text::new(key), move |window, cx| {
                shell.update(cx, |s, cx| act(s, session, window, cx)).ok();
            })
            .icon(icon)
        };
    let mut items = Vec::new();
    if entry.ended.is_none() {
        items.push(row(
            Key::ServerMarkRead,
            IconName::CheckCheck,
            |s, session, _, cx| s.chat.mark_server_read(session, cx),
        ));
    }
    let chat = Rc::clone(chat);
    items.push(
        MenuItem::new(Text::new(Key::ServerCopyAddress), move |_, cx| {
            let address = chat
                .saved_servers()
                .into_iter()
                .find(|s| *s.key == *entry.key)
                .map_or_else(|| entry.key.to_string(), |s| s.address);
            cx.write_to_clipboard(ClipboardItem::new_string(address));
            Toast::new(ToastKind::Success, Text::new(Key::ToastCopied)).show(cx);
        })
        .icon(IconName::Copy),
    );
    let place = place_rows(models, shell, &key, cx);
    if !place.is_empty() {
        let menu = MenuItem::submenu(Text::new(Key::TabPlaceMenu), place);
        items.push(menu.icon(IconName::ArrowRight));
    }
    items.push(MenuItem::separator());
    items.push(row(Key::EndedCloseTab, IconName::X, |s, session, _, cx| {
        s.close_server_tab(session, cx);
    }));
    if entry.ended.is_none() {
        items.push(row(
            Key::LogOut,
            IconName::LogOut,
            |s, session, window, cx| s.confirm_log_out_of(session, window, cx),
        ));
    }
    items.push(
        row(
            Key::ServerRemoveAsk,
            IconName::Trash,
            |s, session, window, cx| s.confirm_remove_server(session, window, cx),
        )
        .danger(),
    );
    items
}

impl ServerShell {
    /// The rows of the + menu (tests).
    pub fn add_menu(shell: &Entity<Self>, cx: &App) -> Vec<MenuItem> {
        let s = shell.read(cx);
        add_items(&s.models, &s.chat, &shell.downgrade(), cx)
    }

    /// The name of the server of `session`, for a text.
    fn server_name(&self, session: SessionId, cx: &App) -> SharedString {
        let servers = self.models.read(cx).servers.read(cx);
        servers
            .entry(session)
            .map(|e| streamer::server_text(&e.key, &e.name, cx))
            .unwrap_or_default()
    }

    /// Closes the tab of `session`; the server stays saved.
    pub(crate) fn close_server_tab(&mut self, session: SessionId, cx: &mut Context<Self>) {
        let navigator = self.models.read(cx).navigator.clone();
        navigator.update(cx, |n, _| n.stay_away(session));
        self.chat.close_server(session, cx);
    }

    /// Asks before logging out of `session` (UI-17): Cancel has the focus;
    /// Escape or a click outside cancels.
    pub(crate) fn confirm_log_out_of(
        &mut self,
        session: SessionId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The dialog hands the focus back on close. The menu that had it
        // is closed by then, so the composer takes it first.
        self.focus_composer(window, cx);
        let shell = cx.entity().downgrade();
        let dialog = ConfirmDialog::ask(
            &self.overlay,
            "log-out",
            Question::log_out(self.server_name(session, cx)),
            ButtonKind::Danger,
            move |_, cx| {
                shell
                    .update(cx, |s, cx| {
                        // The session may have ended while the dialog was open.
                        if s.has_server(session, cx) {
                            s.chat.log_out(session, cx);
                        }
                    })
                    .ok();
            },
            window,
            cx,
        );
        self.confirm_opened(session, &dialog, cx);
    }

    /// Asks before removing the server of `session` from this app.
    pub(crate) fn confirm_remove_server(
        &mut self,
        session: SessionId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = self.server_name(session, cx);
        let servers = self.models.read(cx).servers.read(cx);
        let open = (servers.entry(session)).is_some_and(|e| e.ended.is_none());
        let shell = cx.entity().downgrade();
        let remove = move |_: &mut Window, cx: &mut App| {
            shell
                .update(cx, |s, cx| s.chat.remove_server(session, cx))
                .ok();
        };
        let dialog = ask_remove_server(&self.overlay, name, open, remove, window, cx);
        self.confirm_opened(session, &dialog, cx);
    }

    /// Whether `session` still has a tab.
    fn has_server(&self, session: SessionId, cx: &App) -> bool {
        self.models
            .read(cx)
            .servers
            .read(cx)
            .entry(session)
            .is_some()
    }

    fn confirm_opened(
        &mut self,
        session: SessionId,
        dialog: &Entity<ConfirmDialog>,
        cx: &mut Context<Self>,
    ) {
        self.confirm_about = Some((session, self.own_presence(cx).session));
        self.confirm = Some(dialog.downgrade());
    }

    /// Closes a confirm dialog whose session is gone, or that was opened
    /// over another server than the one shown now.
    pub(crate) fn drop_stale_confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dialog) = self.confirm.as_ref().map(|d| d.entity_id()) else {
            return;
        };
        let shown = self.own_presence(cx).session;
        let fits = self
            .confirm_about
            .is_some_and(|(about, over)| over == shown && self.has_server(about, cx));
        if !fits {
            self.overlay.update(cx, |o, cx| o.close(dialog, window, cx));
            self.confirm = None;
            self.confirm_about = None;
        }
    }
}

/// "Join with an invite link" over the shell. The user stays signed in to
/// every server.
pub(crate) struct JoinDialog {
    models: Entity<ViewModels>,
    host: WeakEntity<OverlayHost>,
    window: AnyWindowHandle,
    field: TextField,
    /// The text that turned out to be no invite.
    invalid: Option<SharedString>,
    _field_events: gpui::Subscription,
}

impl JoinDialog {
    fn open(shell: &ServerShell, window: &mut Window, cx: &mut App) {
        let (models, host) = (shell.models.clone(), shell.overlay.clone());
        let field = TextField::new(Text::new(Key::JoinPlaceholder), false, window, cx)
            .sensitive(window, cx);
        let handle = window.window_handle();
        let dialog = cx.new(|cx| {
            let sub = field.subscribe(window, cx, |this: &mut Self, ev, _, cx| match ev {
                FieldEvent::Submit => this.submit(cx),
                FieldEvent::Changed => {
                    // Enter reports a change too, with the same text (G-601).
                    if this.invalid.is_some() && this.invalid != Some(this.field.value(cx)) {
                        this.invalid = None;
                        cx.notify();
                    }
                }
            });
            Self {
                models,
                host: host.downgrade(),
                window: handle,
                field,
                invalid: None,
                _field_events: sub,
            }
        });
        present(&host, &dialog, window, cx);
        dialog.update(cx, |d, cx| {
            d.field.focus(window, cx);
        });
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        let typed = self.field.value(cx);
        let Some(invite) = invite_input(&typed) else {
            self.invalid = Some(typed);
            cx.notify();
            return;
        };
        close_later(&self.host, cx.entity_id(), self.window, cx);
        // After the dialog closed: what opens next takes the focus.
        let models = self.models.clone();
        cx.defer(move |cx| {
            ViewModels::open_invite(&models, invite, cx);
        });
    }
}

impl Render for JoinDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *Theme::of(cx);
        let me = cx.entity().downgrade();
        let (host, window, view) = (self.host.clone(), self.window, cx.entity_id());
        frame(&t, Text::new(Key::AddMenuJoin))
            .debug_selector(|| "join-dialog".into())
            .child(
                div()
                    .mb(t.space.s2)
                    .text_size(t.text.xs)
                    .font_weight(FontWeight::BOLD)
                    .text_color(t.colors.text_muted)
                    .child(Text::new(Key::JoinLabel).resolve().to_uppercase()),
            )
            .child(self.field.render("join-input".into()))
            .when(self.invalid.is_some(), |d| {
                d.child(error_line(&t, "join-error", Text::new(Key::JoinInvalid)))
            })
            .child(buttons(
                &t,
                "join",
                Text::new(Key::JoinContinue),
                true,
                false,
                move |_, cx| close_later(&host, view, window, cx),
                move |_, cx| drop(me.update(cx, |d, cx| d.submit(cx))),
            ))
    }
}
