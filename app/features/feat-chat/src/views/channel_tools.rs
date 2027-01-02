//! What stands at the end of the channel's header: the box that opens the
//! message search, and the buttons of the pop-outs (UI-80) and the media
//! window (UI-98). The look is J3vb/OwnCord's (AGPL-3.0,
//! `Client/src/pages/main-page/ChatHeader.ts`).

use std::rc::Rc;

use gpui::{
    AnyElement, Context, Div, InteractiveElement as _, IntoElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, px,
};
use owncord_ui::kit::{IconName, icon};
use owncord_ui::{Button, Key, Text, Theme};
use owncord_viewmodel::Popout;

use super::call_panel::{HeaderCall, call_header_button};
use super::probes::probe;
use super::shell::ServerShell;
use crate::actions::ToggleMembers;

/// A button of the header and its icon.
const TOOL: (f32, f32) = (28., 18.);
const SEARCH_W: f32 = 160.;

/// The box that opens the message search under itself.
fn search_box(shell: &ServerShell, cx: &Context<ServerShell>) -> AnyElement {
    let search_header = shell.search_header.clone();
    let t = *Theme::of(cx);
    let c = t.colors;
    owncord_ui::pressable(div().id("header-search"), cx)
        .debug_selector(|| "header-search".into())
        .w(px(SEARCH_W))
        .min_w(px(TOOL.0))
        .h(px(TOOL.0))
        .overflow_hidden()
        .pl(px(6.))
        .pr(px(8.))
        .flex()
        .items_center()
        .gap(px(4.))
        .rounded(t.radius.sm)
        .bg(c.bg_tertiary)
        .border_1()
        .border_color(c.border_control)
        .text_size(t.text.xs)
        .text_color(c.text_muted)
        .cursor_pointer()
        .on_click(cx.listener(|this, _, window, cx| this.focus_message_search(window, cx)))
        .relative()
        .child(super::probes::probe(search_header))
        .child(icon(IconName::Search).size(px(14.)))
        .child(
            div()
                .min_w_0()
                .truncate()
                .child(Text::new(Key::HeaderSearch).resolve()),
        )
        .into_any_element()
}

/// Something the end of the header does: a button, or on a phone a row of its
/// menu.
pub(super) struct Tool {
    pub id: &'static str,
    pub icon: IconName,
    pub label: Key,
    pub on: bool,
    pub press: fn(&mut ServerShell, &mut Window, &mut Context<ServerShell>),
}

impl Tool {
    fn button(self, cx: &Context<ServerShell>) -> Div {
        let me = cx.entity().downgrade();
        let Self { id, press, .. } = self;
        let button = Button::tool(id, self.icon, Text::new(self.label), TOOL, cx)
            .lit(self.on, cx)
            .on_click(move |window, cx| {
                me.update(cx, |s, cx| press(s, window, cx)).ok();
            });
        div().debug_selector(move || id.into()).child(button)
    }
}

/// What opens beside or over the chat of the open channel. Threads is there
/// only where the channel has them; `group` is `Some` in a direct message:
/// whether it is a group's.
pub(super) fn tools(
    shell: &ServerShell,
    group: Option<bool>,
    window: &Window,
    cx: &Context<ServerShell>,
) -> Vec<Tool> {
    let nav = shell.models.read(cx).navigator.read(cx);
    // The other person's profile, or a group's members.
    let people = group.and_then(|group| {
        let (id, label) = match group {
            true => ("dm-members", Key::DmShowMembers),
            false => {
                shell.dm_partner(cx)?;
                ("dm-profile", Key::DmShowProfile)
            }
        };
        Some(Tool {
            id,
            icon: IconName::User,
            label,
            on: shell.right_column_shown(ServerShell::fold(window, cx), cx),
            press: |s, window, cx| s.toggle_members(&ToggleMembers, window, cx),
        })
    });
    let asks_age = shell.asks_age();
    let pins = (!asks_age).then(|| Tool {
        id: "toggle-pins",
        icon: IconName::MapPin,
        label: Key::PinsToggle,
        on: nav.popout_channel(Popout::Pins).is_some(),
        press: |s, window, cx| s.toggle_popout(Popout::Pins, window, cx),
    });
    let threads = shell.offers_threads(cx).then(|| Tool {
        id: "toggle-threads",
        icon: IconName::MessageSquare,
        label: Key::ThreadsTitle,
        on: nav.popout_channel(Popout::Threads).is_some(),
        press: |s, window, cx| s.toggle_popout(Popout::Threads, window, cx),
    });
    let media = (!asks_age && group.is_none()).then(|| Tool {
        id: "toggle-media",
        icon: IconName::Image,
        label: Key::MediaLabel,
        on: shell.open_media().is_some(),
        press: ServerShell::toggle_media,
    });
    [people, pins, threads, media]
        .into_iter()
        .flatten()
        .collect()
}

/// Shows or hides the chat beside the call, while the pane shows a call whose
/// channel has a chat.
pub(super) fn call_chat_button(shell: &ServerShell, cx: &Context<ServerShell>) -> Option<Div> {
    let m = shell.models.read(cx);
    let (session, channel) = m.voice.read(cx).place()?;
    if !(m.call_open(cx) && m.voice_chat_on(session, channel, cx)) {
        return None;
    }
    let shown = m.call_grid.read(cx).choices().chat;
    let label = if shown {
        Key::CallChatHide
    } else {
        Key::CallShowChat
    };
    let me = cx.entity().downgrade();
    let button = Button::tool(
        "call-chat-toggle",
        IconName::MessageSquare,
        Text::new(label),
        TOOL,
        cx,
    )
    .lit(shown, cx)
    .on_click(move |_, cx| {
        me.update(cx, |s, cx| s.keep_call_chat(!shown, cx)).ok();
    });
    Some(
        div()
            .debug_selector(|| "call-chat-toggle".into())
            .child(button),
    )
}

/// Whether the open channel is a direct message, and then whether it is a
/// group's.
pub(super) fn open_group(shell: &ServerShell, cx: &Context<ServerShell>) -> Option<bool> {
    let open = shell.open.as_ref()?;
    let direct = shell.models.read(cx).direct.read(cx);
    Some(direct.entry(open.session, open.channel)?.row.is_group)
}

/// The end of the header: the search, in a direct message the buttons that
/// call, and the [`tools`].
pub(super) fn channel_tools(
    shell: &ServerShell,
    window: &Window,
    cx: &Context<ServerShell>,
) -> Div {
    if ServerShell::on_phone(window, cx) {
        return super::phone::header::tools(shell, window, cx);
    }
    let group = open_group(shell, cx);
    let calls = group.and(shell.open.as_ref()).map(|o| {
        [HeaderCall::Main, HeaderCall::Video].map(|which| {
            let dm = (o.session, o.channel);
            call_header_button(which, &shell.models, &shell.chat, dm, cx)
        })
    });
    let buttons = div()
        .relative()
        .flex_none()
        .flex()
        .items_center()
        .gap(px(4.))
        .child(probe(Rc::clone(&shell.popout_buttons)))
        .children(call_chat_button(shell, cx))
        .children((tools(shell, group, window, cx).into_iter()).map(|tool| tool.button(cx)));
    div()
        .min_w_0()
        // Short of room, the box narrows before the name is cut.
        .flex_shrink(100.)
        .flex()
        .items_center()
        .gap(px(4.))
        .child(search_box(shell, cx))
        .children(calls.into_iter().flatten())
        .when(shell.open.is_some(), |d| d.child(buttons))
}
