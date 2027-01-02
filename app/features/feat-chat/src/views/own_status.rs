//! The user bar's status menu (UI-14, UI-84): the viewer's own card with the
//! custom status line and when it clears, and Online, Idle, Do Not Disturb
//! and Invisible, the last three also for a set time.
//!
//! Ported from J3vb/OwnCord (AGPL-3.0):
//! `Client/src/features/profiles/SelfProfileCard.ts`,
//! `selfProfileCustomStatus.ts`, `selfProfileStatusList.ts` and
//! `Client/src/lib/text/statusChoices.ts`.

use gpui::{
    Anchor, AnchoredPositionMode, AnyElement, App, ClickEvent, Context, FontWeight,
    InteractiveElement as _, IntoElement, MouseDownEvent, ParentElement as _, Pixels, Point,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, anchored, deferred, div,
    point, prelude::FluentBuilder as _, px, relative,
};
use owncord_client::types::{PresenceChange, SessionId, UserStatus};
use owncord_services::avatars::{Spot, member_picture};
use owncord_ui::Avatar;
use owncord_ui::components::status_color;
use owncord_ui::dialog::popup;
use owncord_ui::kit::{self, Button, IconName, icon};
use owncord_ui::scroll_bar::{Bar, WithBar as _};
use owncord_ui::status_end::{is_midnight, midnight, status_clears};
use owncord_ui::{Key, Text, TextField, Theme};
use owncord_viewmodel::now_unix_ms;

use super::channel_menu::until;
use super::chat_bar::Place;
use super::shell::ServerShell;
use custom::{clear_row, custom_row};
use times::status_times;

mod custom;
mod ends;
mod times;
use super::status_menu::{CUSTOM_STATUS_MAX, OwnPresence, one_line, status_name};

const MINUTE: i64 = 60_000;
const HOUR: i64 = 60 * MINUTE;

/// The times a status can hold; `None` is until the viewer changes it.
const TIMES: [(&str, Key, Option<i64>); 6] = [
    ("15m", Key::StatusFor15m, Some(15 * MINUTE)),
    ("1h", Key::StatusFor1h, Some(HOUR)),
    ("8h", Key::StatusFor8h, Some(8 * HOUR)),
    ("24h", Key::StatusFor24h, Some(24 * HOUR)),
    ("3d", Key::StatusFor3d, Some(72 * HOUR)),
    ("forever", Key::StatusForever, None),
];

/// When the custom status goes away.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ClearAfter {
    /// At the coming midnight.
    Today,
    /// This long after it is set, in ms.
    In(i64),
    /// Never.
    Never,
    /// At the end it has already, Unix ms.
    AsSet(i64),
}

impl ClearAfter {
    const CHOICES: [(Self, Key); 5] = [
        (Self::Today, Key::StatusClearToday),
        (Self::In(4 * HOUR), Key::StatusClear4h),
        (Self::In(HOUR), Key::StatusClear1h),
        (Self::In(30 * MINUTE), Key::StatusClear30m),
        (Self::Never, Key::StatusClearNever),
    ];

    /// The choice that says how a custom status ending at `until` stands.
    fn of(until: Option<i64>, now: i64, midnight: i64) -> Self {
        match until.filter(|at| *at > now) {
            None => Self::Never,
            Some(at) if is_midnight(at, midnight) => Self::Today,
            Some(at) => Self::AsSet(at),
        }
    }

    /// The end of a text set at `now`.
    fn at(self, now: i64, midnight: i64) -> Option<i64> {
        match self {
            Self::Today => Some(midnight),
            Self::In(ms) => Some(now + ms),
            Self::Never => None,
            Self::AsSet(at) => Some(at),
        }
    }
}

/// What the status menu holds while it is open.
pub(crate) struct OwnStatus {
    /// The sign-in it was opened for: what is typed or picked is for that
    /// one.
    session: Option<SessionId>,
    /// The custom status being typed.
    pub(crate) field: TextField,
    /// The custom status last read or sent.
    sent: String,
    /// The end picked for it; `None` shows the one it has.
    clear: Option<ClearAfter>,
    /// The status whose times are folded open.
    times_of: Option<UserStatus>,
    /// The press outside that closed the menu, which on the user bar would
    /// open it again.
    shut_at: Option<Point<Pixels>>,
    /// Where the button of the emoji picker is.
    pub(super) emoji_at: Place,
}

impl OwnStatus {
    pub(crate) fn new(window: &mut Window, cx: &mut App) -> Self {
        Self {
            session: None,
            field: TextField::new(Text::new(Key::StatusCustomPlaceholder), false, window, cx),
            sent: String::new(),
            clear: None,
            times_of: None,
            shut_at: None,
            emoji_at: Place::default(),
        }
    }
}

/// How many characters of the limit `raw` takes as it is sent.
fn length(raw: &str) -> usize {
    one_line(raw).chars().count()
}

impl ServerShell {
    /// Opens or closes the status menu (a click on the avatar or name).
    pub fn toggle_status_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.status_menu {
            self.shut_status_menu(cx);
            return;
        }
        if self.own_status.shut_at.take() == Some(window.mouse_position()) {
            return;
        }
        let own = self.own_presence(cx);
        self.own_status.session = own.session;
        let custom = own.custom.unwrap_or_default();
        self.own_status
            .field
            .set_value(custom.to_string(), window, cx);
        self.own_status.sent = custom.to_string();
        self.own_status.clear = None;
        self.own_status.times_of = None;
        self.status_menu = true;
        cx.notify();
    }

    /// Picks `status`, `for_ms` long or until the viewer changes it. A typed
    /// custom status goes with it, else it stays as it is.
    pub fn pick_status(&mut self, status: UserStatus, for_ms: Option<i64>, cx: &mut Context<Self>) {
        let change = PresenceChange {
            status: Some(status),
            until_ms: for_ms.map(|ms| now_unix_ms() + ms),
            ..self.typed_status(false, cx).unwrap_or_default()
        };
        self.send_presence(change, cx);
        self.status_menu = false;
        cx.notify();
    }

    /// Sets the custom status from the field (Enter); an empty field clears
    /// it. A text past the limit stays in the open menu.
    pub fn commit_custom_status(&mut self, cx: &mut Context<Self>) {
        if length(&self.own_status.field.value(cx)) <= CUSTOM_STATUS_MAX {
            self.shut_status_menu(cx);
        }
    }

    /// Closes the menu with what was typed in it.
    pub(super) fn shut_status_menu(&mut self, cx: &mut Context<Self>) {
        if let Some(change) = self.typed_status(false, cx) {
            self.send_presence(change, cx);
        }
        self.status_menu = false;
        cx.notify();
    }

    /// The server on screen changed under the open menu: it goes, and what
    /// was typed for the other one with it.
    pub(crate) fn drop_stale_status_menu(&mut self, cx: &mut Context<Self>) {
        if self.status_menu && self.own_presence(cx).session != self.own_status.session {
            self.status_menu = false;
            cx.notify();
        }
    }

    fn send_presence(&mut self, change: PresenceChange, cx: &mut Context<Self>) {
        if let Some(session) = self.own_status.session {
            self.chat.set_presence(session, change, cx);
        }
    }

    /// The change that sends the typed custom status; `None` when it is the
    /// one already sent (unless `again`) or too long.
    fn typed_status(&mut self, again: bool, cx: &App) -> Option<PresenceChange> {
        let text = one_line(&self.own_status.field.value(cx));
        if text.chars().count() > CUSTOM_STATUS_MAX || (text == self.own_status.sent && !again) {
            return None;
        }
        let clear_at_ms = if text.is_empty() {
            None
        } else {
            let now = now_unix_ms();
            let midnight = midnight(now, self.models.read(cx).tz());
            self.clear_after(now, midnight, cx).at(now, midnight)
        };
        self.own_status.sent.clone_from(&text);
        Some(PresenceChange {
            custom_status: Some(text),
            clear_at_ms,
            ..PresenceChange::default()
        })
    }

    fn clear_after(&self, now: i64, midnight: i64, cx: &App) -> ClearAfter {
        self.own_status
            .clear
            .unwrap_or_else(|| ClearAfter::of(self.own_presence(cx).custom_until_ms, now, midnight))
    }

    /// Picks when the custom status goes. The one already set is sent again
    /// with its new end.
    fn pick_clear(&mut self, clear: ClearAfter, cx: &mut Context<Self>) {
        self.own_status.clear = Some(clear);
        let empty = one_line(&self.own_status.field.value(cx)).is_empty();
        if let Some(change) = (!empty).then(|| self.typed_status(true, cx)).flatten() {
            self.send_presence(change, cx);
        }
        cx.notify();
    }

    fn clear_custom(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.own_status.field.set_value("", window, cx);
        if let Some(change) = self.typed_status(false, cx) {
            self.send_presence(change, cx);
        }
        self.own_status.field.focus(window, cx);
        cx.notify();
    }

    fn fold_times(&mut self, status: UserStatus, cx: &mut Context<Self>) {
        let times = &mut self.own_status.times_of;
        *times = (*times != Some(status)).then_some(status);
        cx.notify();
    }

    /// A press outside the menu closes it, unless it is for something the
    /// menu opened: the emoji picker or the list of ends.
    fn press_outside_status(
        &mut self,
        ev: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.picker_takes_press(ev.position) && !kit::menu_focused(window, cx) {
            self.own_status.shut_at = Some(ev.position);
            self.shut_status_menu(cx);
        }
    }
}

/// The viewer's picture, names and when the custom status goes.
fn header(
    shell: &ServerShell,
    own: &OwnPresence,
    clears: Option<SharedString>,
    cx: &App,
) -> AnyElement {
    let t = *Theme::of(cx);
    let c = t.colors;
    let models = shell.models.read(cx);
    let member = models.own_member(cx).map(|m| &m.row);
    let name = member.map_or_else(SharedString::default, |m| {
        SharedString::from(m.name.to_string())
    });
    let username = member
        .filter(|m| m.name != m.username)
        .map(|m| SharedString::from(m.username.to_string()));
    let picture = own
        .session
        .zip(own.user)
        .and_then(|(s, u)| member_picture(models, s, u, Spot("own-status", 0), cx));
    let small = |text: SharedString| {
        div()
            .truncate()
            .text_size(t.text.xs)
            .text_color(c.text_muted)
            .child(text)
    };
    let custom = own.custom.as_ref().map(|s| {
        div()
            .mt(t.space.s1)
            .overflow_hidden()
            .line_clamp(2)
            .child(SharedString::from(s.to_string()))
    });
    div()
        .mb(t.space.s3)
        .flex()
        .items_center()
        .gap(t.space.s3)
        .child(
            Avatar::new(name.clone(), px(56.))
                .picture(picture)
                .status(own.status, c.bg_primary),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .truncate()
                        .text_size(t.text.lg)
                        .font_weight(FontWeight::BOLD)
                        .text_color(c.header_primary)
                        .child(name),
                )
                .children(username.map(|u| div().truncate().text_color(c.text_muted).child(u)))
                .children(custom)
                .children(clears.map(|line| small(line).debug_selector(|| "status-clears".into()))),
        )
        .into_any_element()
}

/// One status with its note, the end it has, and its times folded open.
fn status_entry(
    shell: &ServerShell,
    own: &OwnPresence,
    (status, note): (UserStatus, Option<Key>),
    cx: &mut Context<ServerShell>,
) -> AnyElement {
    let t = *Theme::of(cx);
    let c = t.colors;
    let current = own.status == status;
    let timed = status != UserStatus::Online;
    let open = timed && shell.own_status.times_of == Some(status);
    let ends = own
        .until_ms
        .filter(|_| current)
        .and_then(|at| until(shell.models.read(cx), at, cx));
    let name = status.as_str();
    let line = |text: SharedString| {
        div()
            .text_size(t.text.xs)
            .text_color(c.text_muted)
            .child(text)
    };
    let row = owncord_ui::pressable(div().id(SharedString::from(format!("status-{name}"))), cx)
        .debug_selector(move || format!("status-{name}"))
        .flex_1()
        .min_w_0()
        .px(px(10.))
        .py(t.space.s2)
        .rounded(t.radius.sm)
        .flex()
        .items_center()
        .gap(px(10.))
        .cursor_pointer()
        .hover(move |s| s.bg(c.bg_hover))
        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
            this.pick_status(status, None, cx);
        }))
        .child(
            div()
                .flex_none()
                .size(px(10.))
                .rounded_full()
                .bg(status_color(status, &c)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .text_color(c.text_normal)
                        .font_weight(FontWeight::MEDIUM)
                        .child(status_name(status)),
                )
                .children(note.map(|k| line(Text::new(k).resolve())))
                .children(ends.map(|text| line(text).debug_selector(|| "status-until".into()))),
        )
        .when(current, |d| {
            d.child(
                icon(IconName::Check)
                    .size(px(16.))
                    .text_color(c.accent_text),
            )
        });
    let fold = timed.then(|| {
        let me = cx.entity().downgrade();
        let glyph = if open {
            IconName::ChevronUp
        } else {
            IconName::ChevronDown
        };
        div()
            .debug_selector(move || format!("status-times-{name}"))
            .flex_none()
            .child(
                Button::icon(
                    SharedString::from(format!("status-times-{name}")),
                    glyph,
                    Text::new(Key::StatusTimes).arg("status", status_name(status)),
                )
                .small()
                .on_click(move |_, cx| {
                    me.update(cx, |s, cx| s.fold_times(status, cx)).ok();
                }),
            )
    });
    let times = open.then(|| status_times(status, cx));
    div()
        .child(div().flex().items_center().child(row).children(fold))
        .children(times)
        .into_any_element()
}

/// Edit Profile, and Copy User ID in Developer Mode.
fn actions(shell: &ServerShell, cx: &mut Context<ServerShell>) -> AnyElement {
    let t = *Theme::of(cx);
    let c = t.colors;
    let action = |id: &'static str, key: Key| {
        owncord_ui::pressable(div().id(id), cx)
            .debug_selector(move || id.into())
            .px(px(10.))
            .py(t.space.s2)
            .rounded(t.radius.sm)
            .cursor_pointer()
            .text_color(c.text_normal)
            .hover(move |s| s.bg(c.bg_hover))
            .child(Text::new(key).resolve())
    };
    div()
        .child(
            action("edit-profile", Key::EditProfile)
                .on_click(cx.listener(|this, _, _, cx| this.edit_profile(cx))),
        )
        .when(shell.chat.developer_mode(), |d| {
            d.child(
                action("copy-user-id", Key::CopyUserId)
                    .on_click(cx.listener(|this, _, _, cx| this.copy_user_id(cx))),
            )
        })
        .into_any_element()
}

/// The open menu, drawn above the user bar.
pub(super) fn status_menu(
    shell: &ServerShell,
    window: &Window,
    cx: &mut Context<ServerShell>,
) -> impl IntoElement + use<> {
    let t = *Theme::of(cx);
    let own = shell.own_presence(cx);
    let now = now_unix_ms();
    let midnight = midnight(now, shell.models.read(cx).tz());
    let until = own.custom_until_ms.filter(|_| own.custom.is_some());
    let clears = status_clears(shell.models.read(cx), until, now, cx);
    let rows = [
        (UserStatus::Online, None),
        (UserStatus::Idle, None),
        (UserStatus::Dnd, Some(Key::StatusDndNote)),
        (UserStatus::Invisible, Some(Key::StatusInvisibleNote)),
    ]
    .map(|entry| status_entry(shell, &own, entry, cx));
    let divider = || div().my(t.space.s2).h(px(1.)).bg(t.colors.border);
    let room = owncord_ui::room(window).height - t.layout.bottom_bar_height - px(16.);
    deferred(
        anchored()
            .position_mode(AnchoredPositionMode::Local)
            .anchor(Anchor::BottomLeft)
            .position(point(px(0.), px(-4.)))
            .snap_to_window()
            .child(
                popup(&t)
                    .bg(t.colors.bg_primary)
                    .p(t.space.s3)
                    .id("status-menu")
                    .debug_selector(|| "status-menu".into())
                    .w(px(300.))
                    .max_h(room)
                    .overflow_y_scroll()
                    .text_size(t.text.sm)
                    .line_height(relative(1.2))
                    .on_mouse_down_out(cx.listener(ServerShell::press_outside_status))
                    .child(header(shell, &own, clears, cx))
                    .child(custom_row(shell, cx))
                    .child(clear_row(shell, now, midnight, cx))
                    .child(divider())
                    .child(div().children(rows))
                    .child(divider())
                    .child(actions(shell, cx))
                    .with_bar(Bar::List),
            ),
    )
    .with_priority(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_end_at_midnight_reads_as_today() {
        let (now, midnight) = (1_000_000, 9_000_000);
        assert_eq!(ClearAfter::of(None, now, midnight), ClearAfter::Never);
        assert_eq!(ClearAfter::of(Some(now), now, midnight), ClearAfter::Never);
        let sent_late = Some(midnight + 11_000);
        assert_eq!(ClearAfter::of(sent_late, now, midnight), ClearAfter::Today);
        let kept = ClearAfter::of(Some(5_000_000), now, midnight);
        assert_eq!(kept.at(now, midnight), Some(5_000_000));
    }

    #[test]
    fn an_end_is_counted_from_the_moment_it_is_sent() {
        assert_eq!(ClearAfter::In(HOUR).at(7, 9), Some(HOUR + 7));
        assert_eq!(ClearAfter::Today.at(7, 9), Some(9));
        assert_eq!(ClearAfter::Never.at(7, 9), None);
    }
}
