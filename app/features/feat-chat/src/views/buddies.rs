//! The Buddies column (design UI-13): the title with how many are online, the
//! search under it (UI-86) and the members.
//!
//! The look is ported from J3vb/OwnCord (AGPL-3.0)
//! `Client/src/styles/app/buddies.css`, and what a row says from
//! `Client/src/features/members/buddies/buddiesRenderer.ts`.

use gpui::{
    AnyElement, App, Context, FontWeight, InteractiveElement as _, IntoElement, KeyDownEvent,
    ParentElement as _, SharedString, Styled as _, Window, div, prelude::FluentBuilder as _, px,
};
use owncord_ui::components::MemberLine;
use owncord_ui::{Key, Text, Theme, streamer};
use owncord_viewmodel::member_groups::{GroupKind, MemberGroup};
use owncord_viewmodel::member_list::Member;

use super::shell::ServerShell;

/// The title and the search, each this high.
const STRIP: f32 = 32.;

/// A group's header text: "Online \u{2014} 3".
pub(super) fn group_label(group: &MemberGroup) -> SharedString {
    let key = match group.kind {
        GroupKind::InGame => Key::MembersInGame,
        GroupKind::Online => Key::MembersOnline,
        GroupKind::Away => Key::MembersAway,
        GroupKind::Dnd => Key::MembersDnd,
        GroupKind::Offline => Key::MembersOffline,
    };
    let count = group.entries.len().to_string();
    Text::new(key).arg("count", count).resolve()
}

/// The second line of a member's row: the game wins over the custom status,
/// and that over the song. Who is offline has their custom status only.
pub(super) fn line(m: &Member, cx: &App) -> Option<MemberLine> {
    let p = &m.presence;
    let shown = |text: &str| streamer::line(text, cx).0;
    let custom = (p.custom_status.as_deref())
        .filter(|s| !s.trim().is_empty())
        .map(|s| MemberLine::Status(shown(s)));
    if !m.status().is_present() {
        return custom;
    }
    if let Some(game) = &p.activity {
        return Some(MemberLine::Game(shown(&game.name)));
    }
    custom.or_else(|| {
        let song = p.listening.as_ref()?;
        let text = Text::new(Key::MemberListening).arg("song", song.player.to_string());
        Some(MemberLine::Song(shown(&text.resolve())))
    })
}

/// "Buddies" and how many of them are online.
fn title(online: usize, total: usize, cx: &App) -> AnyElement {
    let t = *Theme::of(cx);
    let count = Text::new(Key::MembersCount)
        .arg("online", online.to_string())
        .arg("total", total.to_string());
    let heading = Text::new(Key::MembersHeading).resolve().to_uppercase();
    div()
        .debug_selector(|| "member-title".into())
        .h(px(STRIP))
        .flex_none()
        .flex()
        .items_center()
        .justify_between()
        .gap(t.space.s2)
        .px(t.space.s3)
        .text_size(t.text.xs)
        .text_color(t.colors.text_muted)
        .child(
            div()
                .truncate()
                .font_weight(FontWeight::BOLD)
                .child(heading),
        )
        .child(
            div()
                .debug_selector(|| "member-count".into())
                .flex_none()
                .child(count.resolve()),
        )
        .into_any_element()
}

/// The field that narrows the list. Escape empties it, and leaves it when
/// nothing is typed.
fn search(shell: &ServerShell, cx: &mut Context<ServerShell>) -> AnyElement {
    let t = *Theme::of(cx);
    let c = t.colors;
    let leave = cx.listener(|shell: &mut ServerShell, ev: &KeyDownEvent, window, cx| {
        if ev.keystroke.modifiers.modified() || shell.member_rows.search().is_composing(cx) {
            return;
        }
        match ev.keystroke.key.as_str() {
            "escape" if shell.member_rows.search().value(cx).is_empty() => {
                shell.focus_composer(window, cx);
            }
            "escape" => {
                shell.member_rows.clear_search(window, cx);
                cx.notify();
            }
            "down" => shell.member_rows.leave_search_down(window, cx),
            _ => return,
        }
        cx.stop_propagation();
    });
    let field = shell
        .member_rows
        .search()
        .render_plain("member-search".into());
    div()
        .h(px(STRIP))
        .flex_none()
        .px(t.space.s2)
        .py(px(2.))
        .child(
            div()
                .debug_selector(|| "member-search".into())
                .capture_key_down(leave)
                .h(px(28.))
                .flex()
                .items_center()
                .rounded(t.radius.sm)
                .border_1()
                .border_color(c.border_control)
                .bg(c.bg_tertiary)
                .text_size(t.text.xs)
                .child(div().flex_1().min_w_0().child(field)),
        )
        .into_any_element()
}

/// The column on the right.
pub(super) fn column(
    shell: &ServerShell,
    window: &mut Window,
    cx: &mut Context<ServerShell>,
) -> AnyElement {
    // A group DM in the main pane has its own people (D-133).
    if let Some(view) = shell.open_group(cx) {
        return super::group_dm::group_panel(&view, &shell.member_rows.group, cx);
    }
    let t = *Theme::of(cx);
    let c = t.colors;
    let rows = shell.member_rows.element(&shell.models, window, cx);
    let m = shell.models.read(cx);
    let members = m.shown_members().read(cx);
    let (online, total) = (members.online(), members.members().len());
    let searching = shell.member_rows.searching(cx);
    // A list that came has the viewer at least.
    let to_come = !searching && super::placeholders::members_to_come(m, cx);
    let nobody = if searching {
        Key::MembersSearchEmpty
    } else {
        Key::MembersNotLoaded
    };
    let list = match rows {
        Some(rows) => div().size_full().pt(px(8.)).child(rows).into_any_element(),
        None if to_come => super::placeholders::member_rows(cx).into_any_element(),
        None => div()
            .debug_selector(|| "member-list-empty".into())
            .pt(t.space.s4)
            .px(t.space.s4)
            .text_size(t.text.md)
            .text_color(c.text_muted)
            .child(Text::new(nobody).resolve())
            .into_any_element(),
    };
    div()
        .debug_selector(|| "member-list".into())
        .size_full()
        .flex()
        .flex_col()
        .rounded(t.radius.panel)
        .bg(c.bg_secondary)
        .border_1()
        .border_color(c.border)
        .child(title(online, total, cx))
        .child(search(shell, cx))
        .child(
            div()
                .id("member-list")
                .debug_selector(|| "member-rows".into())
                .flex_1()
                .min_h_0()
                .child(list),
        )
        .children(shell.contents.under_members())
        // The call says all of it itself.
        .when(!shell.models.read(cx).call_open(cx), |d| {
            d.child(shell.room_info.clone())
        })
        .into_any_element()
}
