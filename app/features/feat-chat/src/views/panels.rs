//! The left sidebar (server header, channel tree with voice participants,
//! voice panel slot) and the right member list.

use gpui::{
    AnyElement, App, Context, Div, FontWeight, InteractiveElement as _, IntoElement, KeyDownEvent,
    ParentElement as _, SharedString, Stateful, StatefulInteractiveElement as _, Styled as _,
    WeakEntity, Window, div, prelude::FluentBuilder as _, px,
};
use owncord_client::types::{ChannelKind, ChannelRow, SessionId};
use owncord_ui::components::{CategoryHeader, ChannelGlyph, ParticipantMark};
use owncord_ui::kit::{IconName, context_menu, icon};
use owncord_ui::scroll_bar::{Bar, WithBar as _};
use owncord_ui::{Button, ChannelIcon, Key, ServerIcon, Text, Theme, UserText, streamer};
use owncord_viewmodel::member_groups::{GroupKind, MemberGroup};
use owncord_viewmodel::member_list::Member;
use owncord_viewmodel::{ChannelGroup, GroupKey, ModeratorAct, Silence};

use super::channel_list::Plan;
use super::channel_moves;
use super::server_buttons;
use super::server_menu::server_items;
use super::shell::ServerShell;

pub(super) fn glyph(row: &ChannelRow) -> ChannelIcon {
    let glyph = match row.kind {
        ChannelKind::Voice if row.voice.afk => ChannelGlyph::Afk,
        ChannelKind::Voice => ChannelGlyph::Voice,
        ChannelKind::Announcement => ChannelGlyph::Announcement,
        ChannelKind::Forum => ChannelGlyph::Forum,
        _ => ChannelGlyph::Text,
    };
    ChannelIcon {
        glyph,
        private: row.private,
    }
}

/// The left sidebar card.
pub fn sidebar(shell: &ServerShell, cx: &mut Context<ServerShell>) -> impl IntoElement + use<> {
    let t = *Theme::of(cx);
    let c = t.colors;
    let m = shell.models.read(cx);
    let (icon_key, server) = m
        .servers
        .read(cx)
        .active()
        .map(|e| {
            (
                e.key.to_string(),
                streamer::server_text(&e.key, &e.name, cx),
            )
        })
        .unwrap_or_default();
    let tree = m.shown_tree().read(cx);
    let session = tree.session();
    // The Moderation Center stands for no channel.
    let open = (shell.shown_channel(cx)).filter(|_| !m.navigator.read(cx).moderation_open());
    let members = m.shown_members().read(cx);
    // Unknown until the member list came.
    let online =
        (members.session() == session && !members.members().is_empty()).then(|| members.online());
    let plan = Plan::new(shell, open, cx);
    let manages = plan.manages;
    let empty = session.filter(|_| plan.is_empty()).map(|s| {
        let source = manages.then(|| shell.menu_source(s));
        super::create_channel::no_channels(source, cx)
    });
    let to_come = super::placeholders::channels_to_come(m, cx);
    let header =
        (session.or(to_come)).map(|s| server_header(shell, s, icon_key, server, online, cx));
    let buttons = session.and_then(|s| server_buttons::row(shell, s, cx));
    let list = shell.channel_rows.element(shell, plan, cx);
    div()
        .debug_selector(|| "sidebar".into())
        .w(t.layout.sidebar_width)
        .flex_none()
        .flex()
        .flex_col()
        .rounded(t.radius.lg)
        .bg(c.bg_secondary)
        .border_1()
        .border_color(c.border)
        .overflow_hidden()
        .child(
            div()
                .debug_selector(|| "server-menu".into())
                .min_h(t.layout.header_height)
                .flex_none()
                .border_b_1()
                .border_color(c.border)
                .children(header)
                .children(buttons),
        )
        .child(
            div()
                .id("channel-tree")
                .flex_1()
                .min_h_0()
                .on_key_down(cx.listener(|this, ev, window, cx| {
                    if this.channel_rows.keys.on_key(ev, window, cx) {
                        cx.stop_propagation();
                    }
                }))
                .map(|d| match (empty, to_come) {
                    (Some(empty), _) => d.child(empty),
                    (None, Some(_)) => d.child(super::placeholders::channel_rows(cx)),
                    (None, None) => d.relative().children(list),
                }),
        )
        // The voice panel, above the user bar while a call is held or
        // joining (section 10.1, UI-11).
        .children((shell.call_preview(&t)).map(|p| {
            // Above the panel, over the channels.
            div().relative().flex_none().child(p)
        }))
        .child(shell.voice_panel.clone())
}

/// The server's icon and name over the channels, with how many are online:
/// the button of the server menu (UI-48, UI-79).
fn server_header(
    shell: &ServerShell,
    session: SessionId,
    key: String,
    server: SharedString,
    online: Option<usize>,
    cx: &Context<ServerShell>,
) -> impl IntoElement + use<> {
    let t = Theme::of(cx);
    let c = t.colors;
    let models = shell.models.clone();
    let me = cx.entity().downgrade();
    let content = div()
        .w_full()
        .px(t.space.s2)
        .flex()
        .items_center()
        .gap(t.space.s2)
        .child(
            div()
                .debug_selector(|| "server-icon".into())
                .flex_none()
                .child(ServerIcon::new(key.clone(), server.clone(), px(32.)).radius(t.radius.md)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .items_start()
                .child(
                    div()
                        .w_full()
                        .truncate()
                        .font_weight(FontWeight::BOLD)
                        .text_size(t.text.lg)
                        .line_height(px(20.))
                        .text_color(c.header_primary)
                        .child(owncord_ui::streamer::server_name(&key, server, cx)),
                )
                .children(online.map(|n| {
                    div()
                        .debug_selector(|| "server-online".into())
                        .font_weight(FontWeight::NORMAL)
                        .text_size(t.text.xs)
                        .line_height(px(14.))
                        .text_color(c.text_muted)
                        .child(
                            Text::new(Key::ServerOnline)
                                .arg("count", n.to_string())
                                .resolve(),
                        )
                })),
        )
        .child(
            div()
                .debug_selector(|| "server-menu-chevron".into())
                .flex_none()
                .child(
                    icon(IconName::ChevronDown)
                        .size(px(16.))
                        .text_color(c.header_primary),
                ),
        );
    // The line under it takes the last pixel.
    Button::filled_by(
        "server-menu",
        t.layout.header_height - px(1.),
        t.radius.lg,
        content,
    )
    .with_menu_from(move |cx| server_items(&models, &me, session, cx))
}

/// The line under a category without a channel.
pub(super) fn empty_category(group: &ChannelGroup, cx: &App) -> AnyElement {
    let t = Theme::of(cx);
    let id = group.key.id().unwrap_or_default();
    div()
        .debug_selector(move || format!("category-empty-{id}"))
        .pl(px(34.))
        .py(px(4.))
        .text_size(t.text.sm)
        .text_color(t.colors.text_muted)
        .child(Text::new(Key::CategoryEmpty).resolve())
        .into_any_element()
}

/// Names the header of `group` among the rows the keyboard goes through;
/// `None` for the gap of the group without a name.
pub(super) fn category_key(group: &ChannelGroup) -> Option<SharedString> {
    let id = group.key.id()?;
    let has_words = matches!(group.key, GroupKey::Pinned | GroupKey::VoiceFallback);
    (has_words || group.name.is_some()).then(|| format!("category-{id}").into())
}

/// A group's header, row `ix` of `plan`: a click folds it, a right click
/// opens its menu. The group without a name is a gap.
#[allow(clippy::too_many_arguments, reason = "all of it is drawn")]
pub(super) fn category_row(
    shell: &ServerShell,
    plan: &Plan,
    ix: usize,
    group: &ChannelGroup,
    folded: bool,
    below: Option<AnyElement>,
    me: &WeakEntity<ServerShell>,
    cx: &App,
) -> AnyElement {
    let header = match (&group.key, &group.name) {
        (GroupKey::Pinned, _) => CategoryHeader::text(Text::new(Key::PinnedGroup)),
        (GroupKey::VoiceFallback, _) => CategoryHeader::text(Text::new(Key::VoiceCategory)),
        (_, Some(name)) => CategoryHeader::named(UserText::new(name.to_string())),
        (_, None) => return div().h(Theme::of(cx).space.s2).into_any_element(),
    }
    .folded(folded);
    let (Some(session), Some(id), Some(name)) =
        (plan.session(), group.key.id(), category_key(group))
    else {
        return header.into_any_element();
    };
    let (menu, key) = (shell.menu_source(session), group.key.clone());
    let (click, on) = (menu.clone(), key.clone());
    let header = if plan.manages && key != GroupKey::Pinned {
        header.action(super::create_channel::plus(&menu, &key, &id))
    } else {
        header
    };
    let hover = Theme::of(cx).colors.text_normal;
    let selector = name.to_string();
    let focus = shell.channel_rows.keys.drawn_row(ix, name.clone(), cx);
    let el = (focus.on(div().id(name), cx))
        .debug_selector(move || selector)
        .cursor_pointer()
        .hover(move |s| s.text_color(hover))
        .child(header)
        .on_click(move |_, _, cx| click.set_folded(std::slice::from_ref(&on), !folded, cx));
    let el = context_menu(el, move |cx| menu.category(&key, cx)).into_any_element();
    let session = plan.dragging();
    channel_moves::header(shell, session, group, el, below, me, cx)
}

/// A group's header text: "Owner — 1", "Online — 3", "Offline — 2".
pub(crate) fn group_label(group: &MemberGroup) -> SharedString {
    let count = group.entries.len().to_string();
    let text = match (&group.kind, &group.name) {
        (GroupKind::Online, _) => Text::new(Key::MembersOnlineGroup),
        (GroupKind::Offline, _) => Text::new(Key::MembersOfflineGroup),
        (_, name) => Text::new(Key::MembersRoleGroup)
            .arg("role", name.as_deref().unwrap_or_default().to_owned()),
    };
    text.arg("count", count).resolve()
}

/// The line under a member's name: the custom status wins over the game, and
/// the game over the player they listen on.
pub(crate) fn member_line(m: &Member) -> Option<SharedString> {
    let p = &m.presence;
    if let Some(custom) = p.custom_status.as_ref().filter(|s| !s.trim().is_empty()) {
        return Some(SharedString::from(custom.to_string()));
    }
    let (key, arg, name) = match (&p.activity, &p.listening) {
        (Some(game), _) => (Key::MemberPlaying, "game", &game.name),
        (None, Some(song)) => (Key::MemberListening, "song", &song.player),
        (None, None) => return None,
    };
    Some(Text::new(key).arg(arg, name.to_string()).resolve())
}

/// A participant's mute or deafen icon (UI-56). An ordinary mute says
/// nothing on hover, as in the current client.
pub(super) fn silence_mark(silence: Silence) -> ParticipantMark {
    ParticipantMark {
        icon: if silence.deafened {
            IconName::HeadphoneOff
        } else {
            IconName::MicOff
        },
        danger: silence.by_moderator.is_some(),
        tooltip: match silence.by_moderator {
            Some(ModeratorAct::Muted) => Some(Key::ParticipantMutedByModerator),
            Some(ModeratorAct::Deafened) => Some(Key::ParticipantDeafenedByModerator),
            None => silence.deafened.then_some(Key::ParticipantDeafened),
        },
    }
}

/// The member list's title bar: "Members" with the search button, or the
/// search field while it is open (UI-86).
fn member_title(shell: &ServerShell, anybody: bool, cx: &mut Context<ServerShell>) -> AnyElement {
    let t = *Theme::of(cx);
    let c = t.colors;
    let bar = div()
        .h(t.layout.header_height)
        .flex_none()
        .flex()
        .items_center()
        .gap(t.space.s2)
        .border_b_1()
        .border_color(c.border);
    if !shell.member_rows.search_open() {
        let open = cx.listener(|shell: &mut ServerShell, _, window, cx| {
            shell.member_rows.open_search(window, cx);
            cx.notify();
        });
        return bar
            .pl(t.space.s4)
            .pr(t.space.s2)
            .child(
                div()
                    .debug_selector(|| "member-title".into())
                    .flex_1()
                    .font_weight(FontWeight::BOLD)
                    .text_color(c.header_primary)
                    .child(Text::new(Key::MembersHeading).resolve()),
            )
            .when(anybody, |d| {
                d.child(
                    title_icon(
                        "member-search-open",
                        IconName::Search,
                        Key::MembersSearch,
                        cx,
                    )
                    .on_click(open),
                )
            })
            .into_any_element();
    }
    let leave = cx.listener(|shell: &mut ServerShell, ev: &KeyDownEvent, window, cx| {
        if ev.keystroke.modifiers.modified() || shell.member_rows.search().is_composing(cx) {
            return;
        }
        match ev.keystroke.key.as_str() {
            "escape" => shell.close_member_search(window, cx),
            "down" => shell.member_rows.leave_search_down(window, cx),
            _ => return,
        }
        cx.stop_propagation();
    });
    let close = cx.listener(|shell: &mut ServerShell, _, window, cx| {
        shell.close_member_search(window, cx);
    });
    let field = shell.member_rows.search();
    bar.pl(t.space.s3)
        .pr(t.space.s2)
        .capture_key_down(leave)
        .child(
            div()
                .debug_selector(|| "member-search".into())
                .flex_1()
                .min_w_0()
                .child(field.render_search("member-search".into(), cx)),
        )
        .child(
            title_icon(
                "member-search-close",
                IconName::X,
                Key::MembersSearchClose,
                cx,
            )
            .on_click(close),
        )
        .into_any_element()
}

/// An icon button in the member list's title bar.
fn title_icon(id: &'static str, name: IconName, label: Key, cx: &App) -> Stateful<Div> {
    let t = Theme::of(cx);
    let (hover, muted) = (t.colors.bg_hover, t.colors.text_muted);
    owncord_ui::pressable(div().id(id), cx)
        .debug_selector(move || id.into())
        .flex_none()
        .cursor_pointer()
        .p(t.space.s2)
        .rounded(t.radius.sm)
        .hover(move |s| s.bg(hover))
        .tooltip(owncord_ui::kit::tooltip(Text::new(label).resolve()))
        .child(icon(name).size(px(16.)).text_color(muted))
}

impl ServerShell {
    /// Puts the title back; the keys go to the message box.
    fn close_member_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.member_rows.close_search(window, cx);
        self.focus_composer(window, cx);
        cx.notify();
    }
}

/// The right member list card (design UI-13).
pub fn member_list(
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
    let anybody = !m.shown_members().read(cx).members().is_empty();
    let searching = shell.member_rows.searching(cx);
    // A list that came has the viewer at least.
    let to_come = !searching && super::placeholders::members_to_come(m, cx);
    let nobody = if searching {
        Key::MembersSearchEmpty
    } else {
        Key::MembersNotLoaded
    };
    let list = div()
        .id("member-list")
        .debug_selector(|| "member-rows".into())
        .flex_1()
        .min_h_0()
        .map(|d| match rows {
            Some(rows) => d.child(rows),
            None if to_come => d.pt(t.space.s4).child(super::placeholders::member_rows(cx)),
            None => d.pt(t.space.s4).child(
                div()
                    .debug_selector(|| "member-list-empty".into())
                    .px(t.space.s4)
                    .text_size(t.text.md)
                    .text_color(c.text_muted)
                    .child(Text::new(nobody).resolve()),
            ),
        });
    div()
        .debug_selector(|| "member-list".into())
        .size_full()
        .flex()
        .flex_col()
        .rounded(t.radius.lg)
        .bg(c.bg_secondary)
        .border_1()
        .border_color(c.border)
        .child(member_title(shell, anybody, cx))
        .child(list)
        .children(shell.contents.under_members())
        .child(shell.room_info.clone())
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use owncord_client::types::{
        Delta, DeltaKind, GameActivity, MemberRow, PresenceRow, Rev, RoleId, SessionId, UserId,
        UserStatus,
    };
    use owncord_viewmodel::MemberList;
    use owncord_viewmodel::member_groups::{GroupEntry, GroupKind, MemberGroup};

    use super::{group_label, member_line};

    fn group(kind: GroupKind, name: Option<&str>, count: usize) -> MemberGroup {
        MemberGroup {
            kind,
            name: name.map(Arc::from),
            entries: (0..count)
                .map(|index| GroupEntry { index, color: None })
                .collect(),
        }
    }

    #[test]
    fn group_headers_carry_their_counts() {
        let owner = group(GroupKind::Role(RoleId::new(1).unwrap()), Some("Owner"), 1);
        assert_eq!(group_label(&owner).as_ref(), "Owner — 1");
        assert_eq!(
            group_label(&group(GroupKind::Online, None, 3)).as_ref(),
            "Online — 3"
        );
        assert_eq!(
            group_label(&group(GroupKind::Offline, None, 2)).as_ref(),
            "Offline — 2"
        );
    }

    #[test]
    fn a_custom_status_wins_over_the_game() {
        let mut both = PresenceRow::new(UserStatus::Online);
        both.custom_status = Some(Arc::from("brb"));
        both.activity = GameActivity::new("Chess", 0);
        let mut game = PresenceRow::new(UserStatus::Online);
        game.activity = GameActivity::new("Chess", 0);
        let mut blank = PresenceRow::new(UserStatus::Idle);
        blank.custom_status = Some(Arc::from("  "));
        let rows = [both, game, blank];
        let mut l = MemberList::new();
        l.apply(&Delta {
            session_id: SessionId::new(1).unwrap(),
            rev: Rev(1),
            kind: DeltaKind::MembersSnapshot {
                members: rows
                    .into_iter()
                    .zip(1..)
                    .map(|(p, n)| {
                        let name = format!("m{n}");
                        (
                            Arc::new(MemberRow::new(UserId::new(n).unwrap(), &name)),
                            Arc::new(p),
                        )
                    })
                    .collect::<Vec<_>>()
                    .into(),
            },
        });
        let lines: Vec<_> = l
            .members()
            .iter()
            .map(|m| member_line(m).map(|s| s.to_string()))
            .collect();
        assert_eq!(
            lines,
            [Some("brb".into()), Some("Playing Chess".into()), None]
        );
    }
}
