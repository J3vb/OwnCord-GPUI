//! The left sidebar (server, channel tree with voice participants,
//! voice panel slot).

use gpui::{
    AnyElement, App, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, WeakEntity, Window, div,
    prelude::FluentBuilder as _,
};
use owncord_client::types::{ChannelKind, ChannelRow};
use owncord_ui::components::{CategoryHeader, ChannelGlyph, ParticipantMark};
use owncord_ui::kit::{IconName, context_menu};
use owncord_ui::{ChannelIcon, Key, Text, Theme, UserText};
use owncord_viewmodel::member_list::Member;
use owncord_viewmodel::{ChannelGroup, GroupKey, ModeratorAct, Silence};

use super::channel_list::Plan;
use super::channel_moves;
use super::phone::direct_rows::DirectRows;
use super::server_tree;
use super::shell::{Edge, ServerShell};

pub(super) fn glyph(row: &ChannelRow) -> ChannelIcon {
    let glyph = match row.kind {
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
pub fn sidebar(
    shell: &ServerShell,
    window: &Window,
    cx: &mut Context<ServerShell>,
) -> impl IntoElement + use<> {
    let t = *Theme::of(cx);
    let phone = ServerShell::on_phone(window, cx);
    let c = t.colors;
    let m = shell.models.read(cx);
    let server = m.servers.read(cx).active();
    let tree = m.shown_tree().read(cx);
    let session = tree.session();
    // The Moderation Center stands for no channel.
    let open = (shell.shown_channel(cx)).filter(|_| !m.navigator.read(cx).moderation_open());
    let members = m.shown_members().read(cx);
    // Unknown until the member list came.
    let online =
        (members.session() == session && !members.members().is_empty()).then(|| members.online());
    let mut plan = Plan::new(shell, open, cx);
    if phone {
        plan.direct = session.map(|s| DirectRows::new(shell, s, cx));
    }
    let manages = plan.manages;
    let empty = session.filter(|_| plan.is_empty()).map(|s| {
        let source = manages.then(|| shell.menu_source(s));
        super::create_channel::no_channels(source, cx)
    });
    let to_come = super::placeholders::channels_to_come(m, cx);
    let strip = (session.or(to_come)).map(|s| server_tree::strip(shell, s, cx));
    let root = strip.as_ref().and(server).map(|e| {
        let name = SharedString::from(e.name.to_string());
        server_tree::root(e.badge, e.key.as_ref(), name, online, cx)
    });
    let list = shell.channel_rows.element(shell, plan, cx);
    let find = phone.then(|| super::phone::find_button(cx));
    div()
        .debug_selector(|| "sidebar".into())
        .w(shell.list_width(Edge::Left, window, cx))
        .flex_none()
        .flex()
        .flex_col()
        .bg(c.bg_secondary)
        .when(!phone, |d| {
            d.rounded(t.radius.panel).border_1().border_color(c.border)
        })
        .overflow_hidden()
        .children(strip)
        .children(root)
        .children(find)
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
        // A phone has it over its bottom bar.
        .when(!phone, |d| {
            d.children((shell.call_preview(&t)).map(|p| {
                // Above the panel, over the channels.
                div().relative().flex_none().child(p)
            }))
            .child(shell.voice_panel.clone())
        })
}

/// Names the header of `group` among the rows the keyboard goes through;
/// `None` for the group without a name.
pub(super) fn category_key(group: &ChannelGroup) -> Option<SharedString> {
    let id = group.key.id()?;
    let has_words = matches!(group.key, GroupKey::Pinned | GroupKey::VoiceFallback);
    (has_words || group.name.is_some()).then(|| format!("category-{id}").into())
}

/// A group's header, row `ix` of `plan`: a click folds it, a right click
/// opens its menu. The group without a name has none.
pub(super) fn category_row(
    shell: &ServerShell,
    plan: &Plan,
    ix: usize,
    group: &ChannelGroup,
    folded: bool,
    me: &WeakEntity<ServerShell>,
    cx: &App,
) -> AnyElement {
    let header = match (&group.key, &group.name) {
        (GroupKey::Pinned, _) => CategoryHeader::text(Text::new(Key::PinnedGroup)),
        (GroupKey::VoiceFallback, _) => CategoryHeader::text(Text::new(Key::VoiceCategory)),
        (_, Some(name)) => CategoryHeader::named(UserText::new(name.to_string())),
        (_, None) => return div().into_any_element(),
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
        header.action(super::create_channel::plus(&menu, &key, &id, cx))
    } else {
        header
    };
    let hover = Theme::of(cx).colors.bg_hover;
    let selector = name.to_string();
    let focus = shell.channel_rows.keys.drawn_row(ix, name.clone(), cx);
    let el = (focus.on(div().id(name), cx))
        .debug_selector(move || selector)
        .cursor_pointer()
        .hover(move |s| s.bg(hover))
        .child(header)
        .on_click(move |_, _, cx| click.set_folded(std::slice::from_ref(&on), !folded, cx));
    let el = context_menu(el, move |cx| menu.category(&key, cx)).into_any_element();
    let session = plan.dragging();
    channel_moves::header(shell, session, group, el, me, cx)
}

/// The line under the name of somebody in a group conversation: the custom status wins over the game, and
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

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use owncord_client::types::{
        Delta, DeltaKind, GameActivity, MemberRow, PresenceRow, Rev, SessionId, UserId, UserStatus,
    };
    use owncord_viewmodel::MemberList;

    use super::member_line;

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
