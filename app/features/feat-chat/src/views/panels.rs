//! The left sidebar (server header, channel tree with voice participants,
//! voice panel slot) and the right member list.

use gpui::{
    Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use owncord_client::types::ChannelKind;
use owncord_ui::components::{
    CategoryHeader, ChannelGlyph, ChannelRowView, MemberRowView, VoiceParticipantRow, section_label,
};
use owncord_ui::kit::{IconName, icon};
use owncord_ui::{Key, Text, Theme, UserText};
use owncord_viewmodel::GroupKey;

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
    let open = shell.open_channel();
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
            let mut row = ChannelRowView::new(
                ("channel", id.get().unsigned_abs()),
                UserText::new(ch.name.to_string()),
                glyph(ch.kind),
            )
            .active(open == Some(id));
            if is_text {
                row = row.on_click(move |_, cx| {
                    me.update(cx, |s, cx| s.select_channel(id, cx)).ok();
                });
            }
            rows.push(row.into_any_element());
            for p in tree.voice_participants(id) {
                rows.push(
                    VoiceParticipantRow::new(
                        ("participant", p.user.get().unsigned_abs()),
                        UserText::new(p.name.to_string()),
                        p.speaking,
                    )
                    .into_any_element(),
                );
            }
        }
    }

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
                .h(t.layout.header_height)
                .flex_none()
                .px(t.space.s4)
                .flex()
                .items_center()
                .justify_between()
                .border_b_1()
                .border_color(c.border)
                .font_weight(FontWeight::BOLD)
                .text_size(t.text.lg)
                .text_color(c.header_primary)
                .child(div().truncate().child(server))
                .child(icon(IconName::ChevronDown).size(px(16.))),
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
        // The voice panel shows here while a call is held (section 10.1);
        // calls arrive with lane A.
        .child(
            div()
                .id("voice-panel-slot")
                .debug_selector(|| "voice-panel-slot".into()),
        )
}

/// The right member list card.
pub fn member_list(shell: &ServerShell, cx: &mut Context<ServerShell>) -> impl IntoElement + use<> {
    let t = *Theme::of(cx);
    let c = t.colors;
    let members = shell.models.read(cx).members.read(cx).clone();
    let rows = members.members().iter().map(|m| {
        MemberRowView::new(
            ("member", m.user.get().unsigned_abs()),
            UserText::new(m.name.to_string()),
        )
    });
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
        .child(section_label(Text::new(Key::MembersHeading).resolve(), cx))
        .children(rows)
}
