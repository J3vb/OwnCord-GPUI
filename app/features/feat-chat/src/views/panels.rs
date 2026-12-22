//! The left sidebar (server header, channel tree with voice participants,
//! voice panel slot) and the right member list.

use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _,
    px,
};
use owncord_client::types::{ChannelKind, SessionId};
use owncord_ui::components::{
    CategoryHeader, ChannelGlyph, ChannelRowView, MemberRowView, VoiceParticipantRow, section_label,
};
use owncord_ui::kit::{IconName, icon};
use owncord_ui::theme::parse_hex;
use owncord_ui::{Button, Key, Text, Theme, UserText};
use owncord_viewmodel::GroupKey;
use owncord_viewmodel::member_groups::{GroupKind, MemberGroup};
use owncord_viewmodel::member_list::Member;

use super::server_menu::server_items;
use super::shell::ServerShell;

fn glyph(kind: ChannelKind) -> ChannelGlyph {
    if kind == ChannelKind::Voice {
        ChannelGlyph::Voice
    } else {
        ChannelGlyph::Text
    }
}

/// The left sidebar card.
pub fn sidebar(shell: &ServerShell, cx: &mut Context<ServerShell>) -> impl IntoElement + use<> {
    let t = *Theme::of(cx);
    let c = t.colors;
    let m = shell.models.read(cx);
    let server: SharedString = m
        .servers
        .read(cx)
        .active()
        .map(|e| SharedString::from(e.name.to_string()))
        .unwrap_or_default();
    let tree = m.tree.read(cx);
    let activity = m.activity.read(cx);
    let session = tree.session();
    let open = shell.open_channel();
    let members = m.members.read(cx);
    // Unknown until the member list came.
    let online = (members.session() == session && !members.members().is_empty())
        .then(|| online_count(members.groups()));
    let me = cx.entity().downgrade();

    let mut rows = Vec::new();
    for group in tree.groups() {
        rows.push(match (&group.key, &group.name) {
            (GroupKey::VoiceFallback, _) => {
                CategoryHeader::text(Text::new(Key::VoiceCategory)).into_any_element()
            }
            (_, Some(name)) => {
                CategoryHeader::named(UserText::new(name.to_string())).into_any_element()
            }
            (_, None) => div().h(t.space.s2).into_any_element(),
        });
        for ch in &group.channels {
            let id = ch.id;
            let me = me.clone();
            let is_text = ch.kind != ChannelKind::Voice;
            let (unread, mentions) = session.map_or((0, 0), |s| activity.unread(s, id));
            let mut row = ChannelRowView::new(
                ("channel", id.get().unsigned_abs()),
                UserText::new(ch.name.to_string()),
                glyph(ch.kind),
            )
            .active(open == Some(id))
            .unread(unread > 0, mentions);
            row = if is_text {
                row.on_click(move |_, cx| {
                    me.update(cx, |s, cx| s.select_channel(id, cx)).ok();
                })
            } else {
                // A voice channel's row joins it (D-27).
                row.on_click(move |_, cx| {
                    me.update(cx, |s, cx| s.click_voice_channel(id, cx)).ok();
                })
            };
            rows.push(row.into_any_element());
            for p in tree.voice_participants(id) {
                let name = if p.name.is_empty() {
                    Text::new(Key::VoiceUnknownMember).resolve()
                } else {
                    SharedString::from(p.name.to_string())
                };
                rows.push(
                    VoiceParticipantRow::new(
                        ("participant", p.user.get().unsigned_abs()),
                        UserText::new(name),
                        p.speaking,
                    )
                    .into_any_element(),
                );
            }
        }
    }

    let header = session.map(|s| server_header(shell, s, server, online, cx));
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
                .h(t.layout.header_height)
                .flex_none()
                .border_b_1()
                .border_color(c.border)
                .children(header),
        )
        .child(
            div()
                .id("channel-tree")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .pb(t.space.s2)
                .children(rows),
        )
        // The voice panel, above the user bar while a call is held or
        // joining (section 10.1, UI-11).
        .child(shell.voice_panel.clone())
}

/// How many members are not offline.
fn online_count(groups: &[MemberGroup]) -> usize {
    let present = groups.iter().filter(|g| g.kind != GroupKind::Offline);
    present.map(|g| g.entries.len()).sum()
}

/// The server's name over the channels, with how many are online: the
/// button of the server menu (UI-48).
fn server_header(
    shell: &ServerShell,
    session: SessionId,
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
        .justify_between()
        .gap(t.space.s2)
        .child(
            div()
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
                        .child(server),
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
            icon(IconName::ChevronDown)
                .size(px(16.))
                .flex_none()
                .text_color(c.header_primary),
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

/// A group's header text: "OWNER — 1", "ONLINE — 3", "OFFLINE — 2".
pub(crate) fn group_label(group: &MemberGroup) -> SharedString {
    let count = group.entries.len().to_string();
    let text = match (&group.kind, &group.name) {
        (GroupKind::Online, _) => Text::new(Key::MembersOnlineGroup),
        (GroupKind::Offline, _) => Text::new(Key::MembersOfflineGroup),
        (_, name) => Text::new(Key::MembersRoleGroup)
            .arg("role", name.as_deref().unwrap_or_default().to_uppercase()),
    };
    text.arg("count", count).resolve()
}

/// The line under a member's name: the custom status wins over the game.
pub(crate) fn member_line(m: &Member) -> Option<SharedString> {
    let p = &m.presence;
    if let Some(custom) = p.custom_status.as_ref().filter(|s| !s.trim().is_empty()) {
        return Some(SharedString::from(custom.to_string()));
    }
    p.activity.as_ref().map(|game| {
        Text::new(Key::MemberPlaying)
            .arg("game", game.name.to_string())
            .resolve()
    })
}

/// The right member list card (design UI-13).
pub fn member_list(shell: &ServerShell, cx: &mut Context<ServerShell>) -> AnyElement {
    // A group DM in the main pane has its own people (D-133).
    if let Some(view) = shell.open_group(cx) {
        return super::group_dm::group_panel(&view, cx);
    }
    let t = *Theme::of(cx);
    let c = t.colors;
    let m = shell.models.read(cx);
    let members = m.members.read(cx).clone();
    let in_voice = m.tree.read(cx).voice_users();
    let mut rows = Vec::new();
    for group in members.groups() {
        rows.push(section_label(group_label(group), cx).into_any_element());
        for entry in &group.entries {
            let Some(member) = members.members().get(entry.index) else {
                continue;
            };
            rows.push(
                MemberRowView::new(
                    ("member", member.user.get().unsigned_abs()),
                    UserText::new(member.name.to_string()),
                )
                .status(member.status())
                .color(entry.color.as_deref().and_then(parse_hex))
                .line(member_line(member))
                .in_voice(in_voice.contains(&member.user))
                .into_any_element(),
            );
        }
    }
    let empty = rows.is_empty();
    div()
        .id("member-list")
        .debug_selector(|| "member-list".into())
        .w(t.layout.member_list_width)
        .flex_none()
        .rounded(t.radius.lg)
        .bg(c.bg_secondary)
        .border_1()
        .border_color(c.border)
        .overflow_y_scroll()
        .pb(t.space.s2)
        .children(rows)
        .when(empty, |d| {
            d.child(section_label(Text::new(Key::MembersHeading).resolve(), cx))
                .child(
                    div()
                        .px(t.space.s4)
                        .text_size(t.text.md)
                        .text_color(c.text_muted)
                        .child(Text::new(Key::MembersEmpty).resolve()),
                )
        })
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
        assert_eq!(group_label(&owner).as_ref(), "OWNER \u{2014} 1");
        assert_eq!(
            group_label(&group(GroupKind::Online, None, 3)).as_ref(),
            "ONLINE \u{2014} 3"
        );
        assert_eq!(
            group_label(&group(GroupKind::Offline, None, 2)).as_ref(),
            "OFFLINE \u{2014} 2"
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
