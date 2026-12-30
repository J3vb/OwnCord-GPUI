//! What a voice channel's row and the rows of its people say besides their
//! names (UI-182): the lock of a password, the game or song, and the button
//! that listens to somebody's music.
//!
//! The behaviour follows J3vb/OwnCord (AGPL-3.0)
//! `Client/src/features/channels/{voiceRow,voiceUserRow}.view.ts`.

use gpui::{
    AnyElement, App, ElementId, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, div, px,
    relative,
};
use owncord_client::types::{ChannelId, UserId};
use owncord_ui::components::VoiceParticipantRow;
use owncord_ui::kit::{IconName, icon, tooltip};
use owncord_ui::{Key, Text, Theme, streamer};
use owncord_viewmodel::{Doing, VoiceParticipant};

use super::shell::ServerShell;

/// The lock behind the name of `channel`: who joins needs its password.
pub(super) fn lock(channel: ChannelId, cx: &App) -> AnyElement {
    div()
        .id(("voice-lock", channel.get().unsigned_abs()))
        .debug_selector(move || format!("voice-lock-{channel}"))
        .flex_none()
        .tooltip(tooltip(Text::new(Key::RoomLocked).resolve()))
        .child(
            icon(IconName::Lock)
                .size(px(12.))
                .text_color(Theme::of(cx).colors.text_faint),
        )
        .into_any_element()
}

/// `row` with what `p` plays or listens to under their name, and with the
/// music they share: a note, and on another's row than the user's `own` a
/// button.
/// It is in row `at.1` of the channel list.
pub(super) fn doing_and_music(
    row: VoiceParticipantRow,
    at: (&ServerShell, usize),
    p: &VoiceParticipant,
    own: bool,
    name: &SharedString,
    cx: &App,
) -> VoiceParticipantRow {
    let row = match &p.doing {
        Some(what) => {
            let (glyph, key, arg, title) = match what {
                Doing::Game(title) => (IconName::Gamepad2, Key::MemberPlaying, "game", title),
                Doing::Song(title) => (IconName::Music, Key::MemberListening, "song", title),
            };
            let words = Text::new(key).arg(arg, title.to_string()).resolve();
            row.line(glyph, streamer::line(&words, cx))
        }
        None => row,
    };
    if !p.music {
        return row;
    }
    let row = row.first(note(p.user, cx));
    if own {
        row
    } else {
        row.first(listen(at, p.user, name, p.heard, cx))
    }
}

/// The note on the row of `user`, who shares music.
fn note(user: UserId, cx: &App) -> AnyElement {
    div()
        .id(("voice-music", user.get().unsigned_abs()))
        .debug_selector(move || format!("voice-music-{user}"))
        .flex_none()
        .tooltip(tooltip(Text::new(Key::MusicMark).resolve()))
        .child(
            icon(IconName::Music)
                .size(px(14.))
                .text_color(Theme::of(cx).colors.text_muted),
        )
        .into_any_element()
}

/// Whether the row of `p` has the button that listens to their music.
pub(super) fn offers_listen(p: &VoiceParticipant, own: bool) -> bool {
    p.music && !own
}

/// Names that button among the rows the keyboard goes through.
pub(super) fn listen_key(user: UserId) -> ElementId {
    ("voice-listen", user.get().unsigned_abs()).into()
}

/// "Listen" on the row of `user`, who shares music in the user's call;
/// "Listening" while the user does.
fn listen(
    (shell, ix): (&ServerShell, usize),
    user: UserId,
    name: &SharedString,
    on: bool,
    cx: &App,
) -> AnyElement {
    let t = Theme::of(cx);
    let c = t.colors;
    let (glyph, label, tip) = if on {
        let (label, tip) = (Key::MusicRowListening, Key::MusicStopListeningTo);
        (IconName::AudioLines, label, tip)
    } else {
        (
            IconName::Headphones,
            Key::MusicRowListen,
            Key::MusicListenTo,
        )
    };
    let models = shell.models.clone();
    let pill = div()
        .id(listen_key(user))
        .debug_selector(move || format!("voice-listen-{user}"))
        .flex_none()
        .flex()
        .items_center()
        .gap(px(3.))
        .px(px(7.))
        .py(px(1.))
        .rounded_full()
        .border_1()
        .text_size(t.text.xxs)
        .line_height(relative(1.2))
        .font_weight(gpui::FontWeight::BOLD)
        .cursor_pointer();
    let pill = if on {
        (pill
            .border_color(gpui::transparent_black())
            .bg(c.success_fill))
        .text_color(c.on_fill)
    } else {
        (pill.border_color(c.accent).text_color(c.accent_text)).hover(move |s| s.bg(c.bg_hover))
    };
    let tip = Text::new(tip).arg("name", name.to_string()).resolve();
    let keys = &shell.channel_rows.keys;
    (keys.drawn_row(ix, listen_key(user), cx).on(pill, cx))
        .tooltip(tooltip(tip))
        // The row under it opens the call, or is dragged to another channel.
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(move |_, _, cx| {
            cx.stop_propagation();
            models.update(cx, |m, cx| m.listen((!on).then_some(user), cx));
        })
        .child(icon(glyph).size(px(12.)))
        .child(Text::new(label).resolve())
        .into_any_element()
}
