//! The viewer's own presence, how a custom status is cleaned before it is
//! sent, and what the entries under the status card do: Edit profile, Copy
//! User ID and Log out (UI-17, after a confirm). The card itself is
//! `super::own_status`.

use std::sync::Arc;

use gpui::{Context, SharedString, Window};
use owncord_client::types::{SessionId, UserId, UserStatus};
use owncord_ui::components::status_label;
use owncord_ui::{Key, Text, toast};
use owncord_viewmodel::{Member, ServerEntry};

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

/// `raw` as one clean line: line breaks become spaces, control and hidden
/// format characters go, runs of spaces become one, and the ends are trimmed.
pub(super) fn one_line(raw: &str) -> String {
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
    out
}

/// A status line as sent: [`one_line`], cut to [`CUSTOM_STATUS_MAX`]
/// characters without leaving a joiner or variation selector dangling at the
/// end (as the server's `visible_text.go` checks it).
pub fn custom_status_text(raw: &str) -> String {
    let mut cut: String = one_line(raw).chars().take(CUSTOM_STATUS_MAX).collect();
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
    /// The status in the viewer's member row, which the session keeps on
    /// what this device shows (a pick at once); `Online` until one arrives.
    pub status: UserStatus,
    /// When that status ends, Unix ms, when it was set for a while here.
    pub until_ms: Option<i64>,
    /// The custom status line.
    pub custom: Option<Arc<str>>,
    /// When the server clears it, Unix ms.
    pub custom_until_ms: Option<i64>,
}

impl OwnPresence {
    fn new(server: Option<&ServerEntry>, me: Option<&Member>) -> Self {
        let me = me.map(|m| &m.presence);
        let status = me
            .map(|p| p.status)
            .filter(|s| *s != UserStatus::Offline)
            .unwrap_or(UserStatus::Online);
        Self {
            session: server.and_then(|e| e.session),
            user: server.and_then(|e| e.user),
            status,
            until_ms: me.and_then(|p| p.until_ms),
            custom_until_ms: me.and_then(|p| p.custom_until_ms),
            custom: me
                .and_then(|p| p.custom_status.clone())
                .filter(|c| !c.trim().is_empty()),
        }
    }

    /// The line under the own name: the custom status, or the status.
    pub(super) fn line(&self) -> SharedString {
        match &self.custom {
            Some(text) => SharedString::from(text.to_string()),
            None => status_name(self.status),
        }
    }
}

/// The status name the user bar shows.
pub fn status_name(status: UserStatus) -> SharedString {
    Text::new(status_label(status)).resolve()
}

impl ServerShell {
    /// The viewer's own presence, from the member list.
    pub fn own_presence(&self, cx: &gpui::App) -> OwnPresence {
        let m = self.models.read(cx);
        let entry = m.servers.read(cx).active();
        OwnPresence::new(entry, m.own_member(cx))
    }

    /// The viewer's own presence on `server`, shown or not.
    pub(super) fn presence_on(&self, server: &ServerEntry, cx: &gpui::App) -> OwnPresence {
        let m = self.models.read(cx);
        let me = (server.session.zip(server.user))
            .and_then(|(session, me)| m.members_of(session, cx)?.member(me));
        OwnPresence::new(Some(server), me)
    }

    /// Opens the settings window (the user bar's gear) on the tab it showed
    /// last.
    pub fn open_settings(&mut self, cx: &mut Context<Self>) {
        self.status_menu = false;
        let navigator = self.models.read(cx).navigator.clone();
        navigator.update(cx, |n, cx| {
            if n.reopen_settings() {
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
            n.open_settings(owncord_viewmodel::SettingsTab::Account);
            n.request_profile_editor();
            cx.notify();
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
        // The dialog hands the focus back on close. The menu that had it
        // is closed now, so the composer takes it.
        self.focus_composer(window, cx);
        self.confirm_log_out_of(session, window, cx);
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

    pub(super) fn copy_user_id(&mut self, cx: &mut Context<Self>) {
        if let Some(user) = self.own_presence(cx).user {
            toast::copy(user.to_string(), Key::ToastUserIdCopied, cx);
        }
        self.status_menu = false;
        cx.notify();
    }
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
