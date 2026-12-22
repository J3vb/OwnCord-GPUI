//! The user bar's status menu (design UI-14): Online, Idle, Do Not Disturb
//! and Invisible with their notes, the custom status line, Copy User ID and
//! Log out (UI-17, after a confirm). Edit profile joins it with the
//! settings work.
//! Contents as the current client's own-profile card
//! (`Client/src/features/profiles/SelfProfileCard.ts` in J3vb/OwnCord).

use std::sync::Arc;

use gpui::{
    Anchor, AnchoredPositionMode, ClipboardItem, Context, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    Window, anchored, deferred, div, point, prelude::FluentBuilder as _, px,
};
use owncord_client::types::{SessionId, UserId, UserStatus};
use owncord_ui::components::status_color;
use owncord_ui::{ButtonKind, ConfirmDialog, Key, Text, Theme, Toast, ToastKind};

use super::shell::ServerShell;

/// The server's limit for a custom status, in characters.
pub const CUSTOM_STATUS_MAX: usize = 128;

/// Format characters the server refuses (zero-width, bidi marks, BOM, soft
/// hyphen), and blank fillers. The zero-width joiner stays: emoji need it.
fn is_hidden(c: char) -> bool {
    matches!(
        c,
        '\u{00AD}'
            | '\u{180E}'
            | '\u{200B}'
            | '\u{200C}'
            | '\u{200E}'
            | '\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{2064}'
            | '\u{2066}'..='\u{206F}'
            | '\u{FEFF}'
            | '\u{115F}'
            | '\u{1160}'
            | '\u{3164}'
            | '\u{FFA0}'
    )
}

/// The custom status as sent: line breaks become spaces, control and
/// hidden format characters go, runs of spaces become one, and the text is
/// trimmed and cut to [`CUSTOM_STATUS_MAX`] characters without leaving a
/// joiner or variation selector dangling at the end (as the server's
/// `visible_text.go` checks it).
pub fn custom_status_text(raw: &str) -> String {
    let mut out = String::new();
    let mut space = false;
    for c in raw.chars() {
        let c = match c {
            '\n' | '\r' | '\t' | '\u{2028}' | '\u{2029}' => ' ',
            c if c.is_control() || is_hidden(c) => continue,
            c => c,
        };
        if c.is_whitespace() {
            space = !out.is_empty();
            continue;
        }
        if space {
            out.push(' ');
            space = false;
        }
        out.push(c);
    }
    let mut cut: String = out.chars().take(CUSTOM_STATUS_MAX).collect();
    while cut
        .ends_with(|c: char| c == '\u{200D}' || ('\u{FE00}'..='\u{FE0F}').contains(&c) || c == ' ')
    {
        cut.pop();
    }
    cut
}

/// The viewer's own presence in the active session.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OwnPresence {
    /// The session.
    pub session: Option<SessionId>,
    /// The viewer.
    pub user: Option<UserId>,
    /// The status to show: the one picked here, else the one the server
    /// last sent (the server may keep a manual Idle merged away while
    /// another device is active, and then sends nothing back).
    pub status: UserStatus,
    /// The status the server last sent; `Online` until one arrives.
    pub echoed: UserStatus,
    /// The custom status line.
    pub custom: Option<Arc<str>>,
}

/// The status name the user bar shows.
pub fn status_name(status: UserStatus) -> SharedString {
    Text::new(match status {
        UserStatus::Online => Key::Online,
        UserStatus::Idle => Key::StatusIdle,
        UserStatus::Dnd => Key::StatusDnd,
        UserStatus::Invisible => Key::StatusInvisible,
        UserStatus::Offline => Key::Offline,
    })
    .resolve()
}

impl ServerShell {
    /// The viewer's own presence, from the member list.
    pub fn own_presence(&self, cx: &gpui::App) -> OwnPresence {
        let m = self.models.read(cx);
        let entry = m.servers.read(cx).active().cloned();
        let (session, user) = entry.map_or((None, None), |e| (e.session, e.user));
        let me = user.and_then(|u| {
            m.members
                .read(cx)
                .members()
                .iter()
                .find(|x| x.user == u)
                .map(|x| Arc::clone(&x.presence))
        });
        let echoed = me
            .as_ref()
            .map(|p| p.status)
            .filter(|s| *s != UserStatus::Offline)
            .unwrap_or(UserStatus::Online);
        OwnPresence {
            session,
            user,
            echoed,
            status: session
                .and_then(|s| self.chosen_status.get(&s).copied())
                .unwrap_or(echoed),
            custom: me
                .and_then(|p| p.custom_status.clone())
                .filter(|c| !c.trim().is_empty()),
        }
    }

    /// Opens or closes the status menu (a click on the avatar or name).
    pub fn toggle_status_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.status_menu = !self.status_menu;
        if self.status_menu {
            let custom = self.own_presence(cx).custom.unwrap_or_default();
            self.custom_status.set_value(custom.to_string(), window, cx);
        }
        cx.notify();
    }

    /// Picks `status`, keeping the custom status.
    pub fn pick_status(&mut self, status: UserStatus, cx: &mut Context<Self>) {
        let own = self.own_presence(cx);
        if let Some(session) = own.session {
            self.chosen_status.insert(session, status);
            self.chat
                .set_presence(session, Some(status), None, own.echoed, cx);
        }
        self.status_menu = false;
        cx.notify();
    }

    /// Sets the custom status from the field (Enter); an empty field clears
    /// it.
    pub fn commit_custom_status(&mut self, cx: &mut Context<Self>) {
        let text = custom_status_text(&self.custom_status.value(cx));
        self.send_custom(text, cx);
    }

    fn send_custom(&mut self, text: String, cx: &mut Context<Self>) {
        let own = self.own_presence(cx);
        if let Some(session) = own.session {
            self.chat
                .set_presence(session, None, Some(text), own.echoed, cx);
        }
        self.status_menu = false;
        cx.notify();
    }

    /// Opens the settings window (the user bar's gear). It opens on the
    /// first tab of the nav; the window shows its first built page while
    /// that one is not built yet.
    pub fn open_settings(&mut self, cx: &mut Context<Self>) {
        self.status_menu = false;
        let navigator = self.models.read(cx).navigator.clone();
        navigator.update(cx, |n, cx| {
            if n.open_settings(owncord_viewmodel::SettingsTab::ALL[0]) {
                cx.notify();
            }
        });
    }

    /// Opens Settings on Account > Profile (the status menu's Edit
    /// profile, UI-16).
    pub fn edit_profile(&mut self, cx: &mut Context<Self>) {
        self.status_menu = false;
        let navigator = self.models.read(cx).navigator.clone();
        navigator.update(cx, |n, cx| {
            if n.open_settings(owncord_viewmodel::SettingsTab::Account) {
                cx.notify();
            }
        });
    }

    /// Asks before logging out of the active session (UI-17): Cancel has
    /// the focus; Escape or a click outside cancels.
    pub fn confirm_log_out(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.status_menu = false;
        cx.notify();
        let Some(session) = self.own_presence(cx).session else {
            return;
        };
        let server = {
            let m = self.models.read(cx);
            m.servers
                .read(cx)
                .active()
                .map(|e| Arc::clone(&e.name))
                .unwrap_or_default()
        };
        // The dialog hands the focus back on close. The menu that had it
        // is closed now, so the composer takes it.
        self.composer.focus(window, cx);
        let shell = cx.entity().downgrade();
        let dialog = ConfirmDialog::ask(
            &self.overlay,
            "log-out",
            Text::new(Key::LogOut),
            vec![
                Text::new(Key::LogOutBody).arg("server", server.to_string()),
                Text::new(Key::LogOutForgets),
            ],
            Text::new(Key::LogOut),
            ButtonKind::Danger,
            move |_, cx| {
                shell
                    .update(cx, |s, cx| {
                        // The session may have ended while the dialog was open.
                        if s.own_presence(cx).session == Some(session) {
                            s.chat.log_out(session, cx);
                        }
                    })
                    .ok();
            },
            window,
            cx,
        );
        self.confirm_session = Some(session);
        self.confirm = Some(dialog.downgrade());
    }

    /// Closes a confirm dialog whose session is no longer the active one
    /// (it ended, or another server's tab was picked).
    pub(crate) fn drop_stale_confirm(&mut self, cx: &mut Context<Self>) {
        let open = self.confirm.as_ref().is_some_and(|d| d.upgrade().is_some());
        if open && self.own_presence(cx).session != self.confirm_session {
            self.overlay.update(cx, |o, cx| o.clear(cx));
            self.confirm = None;
            self.confirm_session = None;
        }
    }

    /// Whether an open confirm dialog has Cancel focused; `None` when no
    /// dialog is open.
    pub fn confirm_cancel_focused(&self, window: &Window, cx: &gpui::App) -> Option<bool> {
        if self.overlay.read(cx).depth() == 0 {
            return None;
        }
        let dialog = self.confirm.as_ref()?.upgrade()?;
        Some(dialog.read(cx).cancel_focused(window))
    }

    fn copy_user_id(&mut self, cx: &mut Context<Self>) {
        if let Some(user) = self.own_presence(cx).user {
            cx.write_to_clipboard(ClipboardItem::new_string(user.get().to_string()));
            Toast::new(ToastKind::Success, Text::new(Key::ToastUserIdCopied)).show(cx);
        }
        self.status_menu = false;
        cx.notify();
    }
}

fn status_row(
    status: UserStatus,
    note: Option<Key>,
    current: bool,
    cx: &mut Context<ServerShell>,
) -> impl IntoElement + use<> {
    let t = *Theme::of(cx);
    let c = t.colors;
    div()
        .id(SharedString::from(format!("status-{}", status.as_str())))
        .debug_selector(move || format!("status-{}", status.as_str()))
        .px(t.space.s2)
        .py(px(6.))
        .rounded(t.radius.sm)
        .flex()
        .gap(t.space.s2)
        .cursor_pointer()
        .when(current, |d| d.bg(c.bg_active))
        .hover(move |s| s.bg(c.bg_hover))
        .on_click(cx.listener(move |this, _, _, cx| this.pick_status(status, cx)))
        .child(
            div()
                .mt(px(4.))
                .flex_none()
                .size(px(10.))
                .rounded_full()
                .bg(status_color(status, &c)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(
                    div()
                        .text_color(c.text_normal)
                        .font_weight(FontWeight::MEDIUM)
                        .child(status_name(status)),
                )
                .children(note.map(|k| {
                    div()
                        .text_size(t.text.xs)
                        .text_color(c.text_muted)
                        .child(Text::new(k).resolve())
                })),
        )
}

/// The open menu, drawn above the user bar.
pub fn status_menu(shell: &ServerShell, cx: &mut Context<ServerShell>) -> impl IntoElement + use<> {
    let t = *Theme::of(cx);
    let c = t.colors;
    let own = shell.own_presence(cx);
    let rows = [
        (UserStatus::Online, None),
        (UserStatus::Idle, None),
        (UserStatus::Dnd, Some(Key::StatusDndNote)),
        (UserStatus::Invisible, Some(Key::StatusInvisibleNote)),
    ]
    .map(|(s, note)| status_row(s, note, own.status == s, cx).into_any_element());
    let has_custom = own.custom.is_some();
    let divider = || div().my(t.space.s1).h(px(1.)).bg(c.border);
    let action = |id: &'static str, key: Key| {
        div()
            .id(id)
            .debug_selector(move || id.into())
            .px(t.space.s2)
            .py(px(6.))
            .rounded(t.radius.sm)
            .cursor_pointer()
            .text_color(c.text_normal)
            .hover(move |s| s.bg(c.bg_hover))
            .child(Text::new(key).resolve())
    };
    deferred(
        anchored()
            .position_mode(AnchoredPositionMode::Local)
            .anchor(Anchor::BottomLeft)
            .position(point(px(0.), px(-4.)))
            .snap_to_window()
            .child(
                div()
                    .id("status-menu")
                    .debug_selector(|| "status-menu".into())
                    .occlude()
                    .w(px(260.))
                    .p(t.space.s2)
                    .rounded(t.radius.md)
                    .bg(c.bg_secondary)
                    .border_1()
                    .border_color(c.border)
                    .shadow_lg()
                    .text_size(t.text.sm)
                    .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                        this.status_menu = false;
                        cx.notify();
                    }))
                    .children(rows)
                    .child(divider())
                    .child(
                        div()
                            .debug_selector(|| "custom-status".into())
                            .px(t.space.s1)
                            .py(t.space.s1)
                            .child(shell.custom_status.render("custom-status".into())),
                    )
                    .when(has_custom, |d| {
                        d.child(
                            action("status-clear-custom", Key::StatusClearCustom).on_click(
                                cx.listener(|this, _, _, cx| this.send_custom(String::new(), cx)),
                            ),
                        )
                    })
                    .child(divider())
                    .child(
                        action("edit-profile", Key::EditProfile)
                            .on_click(cx.listener(|this, _, _, cx| this.edit_profile(cx))),
                    )
                    .child(
                        action("copy-user-id", Key::CopyUserId)
                            .on_click(cx.listener(|this, _, _, cx| this.copy_user_id(cx))),
                    )
                    .child(divider())
                    .child(
                        action("log-out", Key::LogOut)
                            .text_color(c.red)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.confirm_log_out(window, cx);
                            })),
                    ),
            ),
    )
    .with_priority(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_custom_status_is_one_clean_line_of_at_most_128_characters() {
        assert_eq!(custom_status_text("  heads down \n"), "heads down");
        assert_eq!(custom_status_text("heads\ndown"), "heads down");
        assert_eq!(custom_status_text("a\u{0007}b\u{200B}c"), "abc");
        assert_eq!(custom_status_text("a  \u{2028} b"), "a b");
        let joined = format!("{}\u{1F469}\u{200D}\u{1F4BB}", "x".repeat(126));
        assert_eq!(
            custom_status_text(&joined),
            format!("{}\u{1F469}", "x".repeat(126))
        );
        let long = "é".repeat(200);
        assert_eq!(custom_status_text(&long).chars().count(), 128);
        assert_eq!(custom_status_text("   "), "");
    }
}
