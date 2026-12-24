//! What a voice channel's row and the rows of its people say besides their
//! names (UI-182): the lock of a password, the game or song, and the button
//! that listens to somebody's music.
//!
//! The behaviour follows J3vb/OwnCord (AGPL-3.0)
//! `Client/src/features/channels/{voiceRow,voiceUserRow}.view.ts`.

use gpui::{
    AnyElement, App, InteractiveElement as _, IntoElement, MouseButton, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, div, px,
};
use owncord_client::types::{ChannelId, UserId};
use owncord_ui::components::{ParticipantMark, VoiceParticipantRow};
use owncord_ui::kit::{IconName, icon, tooltip};
use owncord_ui::{Key, Text, Theme, UserText};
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
                .size(px(13.))
                .text_color(Theme::of(cx).colors.text_muted),
        )
        .into_any_element()
}

/// `row` with what `p` plays or listens to under their name, and with the
/// music they share: a mark on the user's `own` row, a button on another's.
pub(super) fn doing_and_music(
    row: VoiceParticipantRow,
    shell: &ServerShell,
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
            row.line(glyph, UserText::new(words))
        }
        None => row,
    };
    match (p.music, own) {
        (false, _) => row,
        (true, true) => row.mark(ParticipantMark {
            icon: IconName::Music,
            danger: false,
            tooltip: Some(Key::MusicMark),
        }),
        (true, false) => row.end(listen(shell, p.user, name, p.heard, cx)),
    }
}

/// "Listen" on the row of `user`, who shares music in the user's call;
/// "Listening" while the user does.
fn listen(
    shell: &ServerShell,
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
    let id = ("voice-listen", user.get().unsigned_abs());
    let models = shell.models.clone();
    let pill = div()
        .id(id)
        .debug_selector(move || format!("voice-listen-{user}"))
        .flex_none()
        .flex()
        .items_center()
        .gap(px(4.))
        .px(px(7.))
        .py(px(1.))
        .rounded_full()
        .border_1()
        .text_size(t.text.xs)
        .font_weight(gpui::FontWeight::SEMIBOLD)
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
    (shell.channel_rows.row(id, cx).on(pill, cx))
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
