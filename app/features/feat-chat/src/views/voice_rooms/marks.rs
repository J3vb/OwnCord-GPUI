//! The marks at the end of a voice channel's row and the line that says why
//! the user cannot join. The look follows J3vb/OwnCord (AGPL-3.0)
//! `Client/src/styles/app/channel-flags.css`.

use gpui::{
    AnyElement, App, InteractiveElement as _, IntoElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px, relative,
};
use owncord_client::types::{ChannelRow, SessionId};
use owncord_ui::components::{ChannelRowView, live_badge};
use owncord_ui::kit::{IconName, icon, tooltip};
use owncord_ui::{Key, Text, Theme};

use crate::views::shell::ServerShell;
use crate::views::{voice_gate, voice_person};

/// Adds the marks of voice channel `row` to its `view`.
pub(in crate::views) fn row_marks(
    shell: &ServerShell,
    session: Option<SessionId>,
    row: &ChannelRow,
    view: ChannelRowView,
    cx: &App,
) -> ChannelRowView {
    let Some(session) = session else {
        return view;
    };
    let info = shell.room_info(session, row, cx);
    let t = Theme::of(cx);
    let quiet = t.colors.text_micro;
    let mut view = view.in_call(shell.rooms.call == Some((session, row.id)));
    if row.voice.locked {
        view = view.after_name(voice_person::lock(row.id, cx));
    }
    if info.afk {
        let hint = Text::new(Key::RoomAfkHint).resolve();
        view = (view.hint(hint)).trailing(mark("room-afk-mark", IconName::Moon, Key::RoomAfk, cx));
    }
    if row.voice.join_to_create || row.voice.temporary {
        view = room_mark(row.voice.join_to_create, view, cx);
    }
    if let Some((people, most)) = info.people {
        view = view.trailing(
            div()
                .id(("voice-room-count", row.id.get().unsigned_abs()))
                .debug_selector(|| "voice-room-count".into())
                .flex_none()
                .text_size(t.text.xxs)
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(quiet)
                .tooltip(tooltip(
                    Text::new(Key::RoomCountTip)
                        .arg("connected", people.to_string())
                        .arg("max", most.to_string())
                        .resolve(),
                ))
                .child(format!("{people}/{most}"))
                .into_any_element(),
        );
    }
    if let Some(timer) = shell.rooms.timers.get(&row.id) {
        view = view.trailing(timer.clone().into_any_element());
    }
    let tree = shell.models.read(cx).shown_tree().read(cx);
    if (tree.voice_participants(row.id).iter()).any(|p| p.live) {
        view = view.trailing(live_badge(cx).into_any_element());
    }
    // Last: why it cannot be joined is the row's own hover text.
    match voice_gate::join_lock(shell.models.read(cx), session, row.id, cx) {
        Some(why) => view.frozen(true).hint(why.resolve()),
        None => view,
    }
}

/// "Create" on a channel that makes a room for whoever joins, or "Temp" on
/// such a room (UI-114).
fn room_mark(makes_rooms: bool, view: ChannelRowView, cx: &App) -> ChannelRowView {
    let (name, glyph, label, hint) = if makes_rooms {
        let (label, hint) = (Key::RoomCreateMark, Key::RoomCreateHint);
        ("room-create-mark", IconName::Plus, label, hint)
    } else {
        let (label, hint) = (Key::RoomTempMark, Key::RoomTempHint);
        ("room-temp-mark", IconName::Clock, label, hint)
    };
    (view.hint(Text::new(hint).resolve())).trailing(mark(name, glyph, label, cx))
}

/// What a room is besides a voice channel, called `name` in tests.
fn mark(name: &'static str, glyph: IconName, label: Key, cx: &App) -> AnyElement {
    let t = Theme::of(cx);
    div()
        .debug_selector(move || name.into())
        .flex_none()
        .flex()
        .items_center()
        .gap(px(3.))
        .text_size(t.text.xxs)
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(t.colors.text_micro)
        .child(icon(glyph).size(px(11.)))
        .child(Text::new(label).resolve())
        .into_any_element()
}

/// Under voice channel `row` while a timeout or the new-member wait keeps the
/// user out: until when.
pub(in crate::views) fn restriction(
    shell: &ServerShell,
    session: Option<SessionId>,
    row: &ChannelRow,
    cx: &App,
) -> Option<AnyElement> {
    let (m, id) = (shell.models.read(cx), row.id);
    let why = voice_gate::restriction(m, session?, id, cx)?;
    let t = Theme::of(cx);
    Some(
        div()
            .debug_selector(move || format!("voice-timeout-{id}"))
            .pl(px(27.))
            .pr(t.space.s2)
            .pb(px(4.))
            .text_size(t.text.xs)
            .line_height(relative(1.25))
            .text_color(t.colors.text_muted)
            .child(why.resolve())
            .into_any_element(),
    )
}
