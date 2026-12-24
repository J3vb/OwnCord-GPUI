//! The left sidebar (server header, channel tree with voice participants,
//! voice panel slot) and the right member list.

use gpui::{
    AnyElement, App, Context, Div, ElementId, FontWeight, InteractiveElement as _, IntoElement,
    KeyDownEvent, ParentElement as _, SharedString, Stateful, StatefulInteractiveElement as _,
    Styled as _, WeakEntity, Window, div, prelude::FluentBuilder as _, px,
};
use owncord_client::types::{ChannelId, ChannelKind, ChannelRow, SessionId};
use owncord_services::{Person, Spot, member_picture, opens_profile};
use owncord_ui::components::{
    CategoryHeader, ChannelGlyph, ChannelRowView, ParticipantMark, VoiceParticipantRow,
};
use owncord_ui::kit::{IconName, context_menu, icon};
use owncord_ui::scroll_bar::{Bar, WithBar as _};
use owncord_ui::{Button, ChannelIcon, Key, ServerIcon, Text, Theme, UserText};
use owncord_viewmodel::member_groups::{GroupKind, MemberGroup};
use owncord_viewmodel::member_list::Member;
use owncord_viewmodel::{ChannelGroup, FoldedRow, GroupKey, ModeratorAct, Right, Silence};

use super::channel_moves;
use super::server_buttons;
use super::server_menu::server_items;
use super::shell::ServerShell;
use super::voice_rooms;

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
        .map(|e| (e.key.to_string(), SharedString::from(e.name.to_string())))
        .unwrap_or_default();
    let tree = m.shown_tree().read(cx);
    let activity = m.activity.read(cx);
    let session = tree.session();
    // The Moderation Center stands for no channel.
    let open = (shell.shown_channel(cx)).filter(|_| !m.navigator.read(cx).moderation_open());
    let members = m.shown_members().read(cx);
    // Unknown until the member list came.
    let online = (members.session() == session && !members.members().is_empty())
        .then(|| online_count(members.groups()));
    let me = cx.entity().downgrade();
    let server_key = session.and_then(|s| m.server_key(s, cx));
    let call = m.voice.read(cx).place();
    let shell_weak = me.clone();
    let viewer = shell.own_presence(cx).user;

    let mut rows = Vec::new();
    let keys = &shell.channel_rows;
    keys.begin();
    let pins = m.sidebar_pins.read(cx);
    let may_pin = session.is_some_and(|s| pins.supported(s));
    let manages = session.is_some_and(|s| m.rights(s, cx).has(Right::MANAGE_CHANNELS));
    let groups = session.map_or_else(Vec::new, |s| m.sidebar_groups(s, cx));
    for group in &groups {
        let folded = server_key.is_some_and(|s| m.layout.read(cx).folded(s, &group.key));
        // Its channels may all be pinned: then it is not empty.
        let empty = !folded
            && tree.groups().iter().all(|g| g.key != group.key)
            && group.key != GroupKey::Pinned;
        let below = empty.then(|| empty_category(group, cx));
        rows.push(category_row(shell, session, group, folded, below, &me, cx));
        for ch in &group.channels {
            let id = ch.id;
            let me = me.clone();
            let is_text = ch.kind != ChannelKind::Voice;
            let (unread, mentions) = session.map_or((0, 0), |s| activity.unread(s, id));
            let muted = is_text && session.is_some_and(|s| m.muted(s, id, cx).is_some());
            // A voice row draws mentions only, a muted one too.
            let unread = is_text && !muted && unread > 0;
            let shown = FoldedRow {
                kind: ch.kind,
                open: open == Some(id),
                unread,
                mentions,
                muted,
                occupied: !tree.voice_participants(id).is_empty()
                    || (call.is_some() && call == session.map(|s| (s, id))),
            };
            let left_out = session.is_some_and(|s| m.left_out(s, id, shown.open, cx));
            if left_out || (folded && !shown.shows()) {
                continue;
            }
            let mut row = ChannelRowView::new(
                ("channel", id.get().unsigned_abs()),
                UserText::new(ch.name.to_string()),
                glyph(ch),
            )
            .active(open == Some(id))
            .unread(unread, mentions)
            .muted(muted)
            .focus(keys.row(row_key(id), cx));
            if ch.nsfw {
                row = row.trailing(super::age_gate::mark(id, cx));
            }
            let join = me.clone();
            row = if is_text {
                row.on_click(move |_, cx| {
                    join.update(cx, |s, cx| s.select_channel(id, cx)).ok();
                })
            } else {
                // A voice channel's row joins it (D-27).
                voice_rooms::row_marks(shell, session, ch, row, cx).on_click(move |_, cx| {
                    join.update(cx, |s, cx| s.click_voice_channel(id, cx)).ok();
                })
            };
            let el = div()
                .id(("channel-menu", id.get().unsigned_abs()))
                .debug_selector(move || format!("channel-{id}"))
                .child(row);
            // A voice row without a chat may have nothing to offer.
            let offers = |s| {
                is_text
                    || may_pin
                    || manages
                    || m.voice_chat_on(s, id, cx)
                    || !shell.menu_source(s).channel(id, cx).is_empty()
            };
            let row = match session.filter(|s| offers(*s)) {
                Some(s) => {
                    let menu = shell.menu_source(s);
                    context_menu(el, move |cx| menu.channel(id, cx)).into_any_element()
                }
                None => el.into_any_element(),
            };
            let row =
                channel_moves::drag_channel(shell, session, &group.key, ch, row, &shell_weak, cx);
            let place = |all, cx: &App| {
                channel_moves::drop_on_channel(shell, session, &group.key, id, all, &shell_weak, cx)
            };
            if is_text {
                let threads = session
                    .filter(|_| !folded)
                    .map(|s| super::followed_threads::rows(shell, s, id, muted, cx));
                let all = match threads {
                    Some(threads) if !threads.is_empty() => {
                        div().child(row).children(threads).into_any_element()
                    }
                    _ => row,
                };
                rows.push(place(all, cx));
                continue;
            }
            let mut parts = vec![row];
            parts.extend(voice_rooms::status_line(shell, session, ch, &me, cx));
            for p in tree.voice_participants(id) {
                let name = if p.name.is_empty() {
                    Text::new(Key::VoiceUnknownMember).resolve()
                } else {
                    SharedString::from(p.name.to_string())
                };
                let mut row = VoiceParticipantRow::new(
                    ("participant", p.user.get().unsigned_abs()),
                    UserText::new(name.clone()),
                    p.speaking,
                )
                .video(p.camera, p.live)
                .picture(session.and_then(|s| {
                    let spot = Spot("participant", p.user.get());
                    member_picture(shell.models.read(cx), s, p.user, spot, cx)
                }));
                if session.is_some() {
                    let key = ("participant", p.user.get().unsigned_abs());
                    row = row.focus(keys.row(key, cx));
                }
                if p.camera || p.live || p.music {
                    let (me, user) = (shell_weak.clone(), p.user);
                    row = row.on_click(move |_, cx| {
                        me.update(cx, |s, cx| s.click_participant(id, user, cx))
                            .ok();
                    });
                } else if let Some(session) = session {
                    row = row.on_person(opens_profile(Person {
                        session,
                        user: p.user,
                    }));
                }
                if p.music {
                    row = row.mark(ParticipantMark {
                        icon: IconName::Music,
                        danger: false,
                        tooltip: Some(Key::MusicMark),
                    });
                }
                if let Some(silence) = p.silence {
                    row = row.mark(silence_mark(silence));
                }
                if let Some(session) = session.filter(|_| viewer != Some(p.user)) {
                    if shell.chat.peer_sound(session, p.user, cx).heard().percent() == 0 {
                        row = row.mark(ParticipantMark {
                            icon: IconName::VolumeX,
                            danger: false,
                            tooltip: Some(Key::ParticipantMutedForYou),
                        });
                    }
                    let (shell, user) = (shell_weak.clone(), p.user);
                    row = row.on_menu(move |at, window, cx| {
                        drop(shell.update(cx, |s, cx| {
                            s.open_volume_menu(session, user, at, window, cx);
                        }));
                    });
                }
                if let (Some(session), Some(shield)) = (session, &p.shield) {
                    let (size, shell) = (16., &shell_weak);
                    row = row.end(super::identity::shield_mark(
                        shell, session, p.user, shield, size, cx,
                    ));
                }
                let row = row.into_any_element();
                parts.push(voice_rooms::draggable(
                    shell, session, id, p.user, name, row, cx,
                ));
            }
            rows.push(place(voice_rooms::room(id, parts, me, cx), cx));
        }
    }

    keys.end(open.map(row_key).as_ref());

    let empty = session.filter(|_| groups.is_empty()).map(|s| {
        let source = manages.then(|| shell.menu_source(s));
        super::create_channel::no_channels(source, cx)
    });
    let to_come = super::placeholders::channels_to_come(m, cx);
    let header =
        (session.or(to_come)).map(|s| server_header(shell, s, icon_key, server, online, cx));
    let buttons = session.and_then(|s| server_buttons::row(shell, s, cx));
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
                .overflow_y_scroll()
                .on_key_down(cx.listener(|this, ev, window, cx| {
                    if this.channel_rows.on_key(ev, window, cx) {
                        cx.stop_propagation();
                    }
                }))
                .pb(t.space.s2)
                // Beside the bar.
                .pr(px(3.))
                .children(rows)
                .children(empty)
                .children(to_come.map(|_| super::placeholders::channel_rows(cx)))
                .with_bar_of(keys.scroll(), Bar::List),
        )
        // The voice panel, above the user bar while a call is held or
        // joining (section 10.1, UI-11).
        .children(shell.call_preview().map(|p| {
            // Above the panel, over the channels.
            div().relative().flex_none().child(
                div()
                    .absolute()
                    .left(t.space.s2)
                    .bottom(t.space.s2)
                    .child(gpui::deferred(p)),
            )
        }))
        .child(shell.voice_panel.clone())
}

/// Names a channel's row among the rows the keyboard goes through.
fn row_key(channel: ChannelId) -> ElementId {
    ("channel", channel.get().unsigned_abs()).into()
}

/// How many members are not offline.
fn online_count(groups: &[MemberGroup]) -> usize {
    let present = groups.iter().filter(|g| g.kind != GroupKind::Offline);
    present.map(|g| g.entries.len()).sum()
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
                .child(ServerIcon::new(key, server.clone(), px(32.)).radius(t.radius.md)),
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
fn empty_category(group: &ChannelGroup, cx: &App) -> AnyElement {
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

/// A group's header: a click folds it, a right click opens its menu. The
/// group without a name is a gap.
fn category_row(
    shell: &ServerShell,
    session: Option<SessionId>,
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
    let (Some(session), Some(id)) = (session, group.key.id()) else {
        return header.into_any_element();
    };
    let (menu, key) = (shell.menu_source(session), group.key.clone());
    let (click, on) = (menu.clone(), key.clone());
    let rights = shell.models.read(cx).rights(session, cx);
    let header = if rights.has(Right::MANAGE_CHANNELS) && key != GroupKey::Pinned {
        header.action(super::create_channel::plus(&menu, &key, &id))
    } else {
        header
    };
    let hover = Theme::of(cx).colors.text_normal;
    let name = SharedString::from(format!("category-{id}"));
    let selector = name.to_string();
    let focus = shell.channel_rows.row(name.clone(), cx);
    let el = (focus.on(div().id(name), cx))
        .debug_selector(move || selector)
        .cursor_pointer()
        .hover(move |s| s.text_color(hover))
        .child(header)
        .on_click(move |_, _, cx| click.set_folded(std::slice::from_ref(&on), !folded, cx));
    let el = context_menu(el, move |cx| menu.category(&key, cx)).into_any_element();
    channel_moves::header(shell, session, group, el, below, me, cx)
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
fn silence_mark(silence: Silence) -> ParticipantMark {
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
    let escape = cx.listener(|shell: &mut ServerShell, ev: &KeyDownEvent, window, cx| {
        let plain = ev.keystroke.key == "escape" && !ev.keystroke.modifiers.modified();
        if plain && !shell.member_rows.search().is_composing(cx) {
            cx.stop_propagation();
            shell.close_member_search(window, cx);
        }
    });
    let close = cx.listener(|shell: &mut ServerShell, _, window, cx| {
        shell.close_member_search(window, cx);
    });
    let field = shell.member_rows.search();
    bar.pl(t.space.s3)
        .pr(t.space.s2)
        .capture_key_down(escape)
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
        self.composer.focus(window, cx);
        cx.notify();
    }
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
    let rows = shell.member_rows.element(&shell.models, cx);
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
        .w(t.layout.member_list_width)
        .flex_none()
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
