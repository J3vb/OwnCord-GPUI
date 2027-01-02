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

/// A direct message's button for the column beside it: the other person's
/// profile, or a group's members.
fn dm_button(
    shell: &ServerShell,
    group: Option<bool>,
    window: &Window,
    cx: &Context<ServerShell>,
) -> Option<Div> {
    let (id, label) = match group? {
        true => ("dm-members", Key::DmShowMembers),
        false => {
            shell.dm_partner(cx)?;
            ("dm-profile", Key::DmShowProfile)
        }
    };
    let me = cx.entity().downgrade();
    let on = shell.right_column_shown(ServerShell::fold(window), cx);
    let button = Button::tool(id, IconName::User, Text::new(label), TOOL, cx)
        .lit(on, cx)
        .on_click(move |window, cx| {
            me.update(cx, |s, cx| s.toggle_members(&ToggleMembers, window, cx))
                .ok();
        });
    Some(div().debug_selector(move || id.into()).child(button))
}

/// Shows or hides the chat beside the call, while the pane shows a call whose
/// channel has a chat.
fn call_chat_button(shell: &ServerShell, cx: &Context<ServerShell>) -> Option<Div> {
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

/// The end of the header; `call` is the button that calls the other person
/// of a direct message. Threads is there only where the channel has them.
pub(super) fn channel_tools(
    shell: &ServerShell,
    window: &Window,
    cx: &Context<ServerShell>,
) -> Div {
    let m = shell.models.read(cx);
    let nav = m.navigator.read(cx);
    let open = shell.open.is_some();
    // `Some` in a direct message: whether it is a group's.
    let group = shell.open.as_ref().and_then(|o| {
        let entry = m.direct.read(cx).entry(o.session, o.channel)?;
        Some(entry.row.is_group)
    });
    let calls = group.and(shell.open.as_ref()).map(|o| {
        [HeaderCall::Main, HeaderCall::Video].map(|which| {
            let dm = (o.session, o.channel);
            call_header_button(which, &shell.models, &shell.chat, dm, cx)
        })
    });
    let tool = |id: &'static str, glyph: IconName, label: Key, on: bool| {
        Button::tool(id, glyph, Text::new(label), TOOL, cx).lit(on, cx)
    };
    let popout = |popout: Popout, id: &'static str, glyph: IconName, label: Key| {
        let me = cx.entity().downgrade();
        let on = nav.popout_channel(popout).is_some();
        let button = tool(id, glyph, label, on).on_click(move |window, cx| {
            me.update(cx, |s, cx| s.toggle_popout(popout, window, cx))
                .ok();
        });
        div().debug_selector(move || id.into()).child(button)
    };
    let me = cx.entity().downgrade();
    let buttons = div()
        .relative()
        .flex_none()
        .flex()
        .items_center()
        .gap(px(4.))
        .child(probe(Rc::clone(&shell.popout_buttons)))
        .children(call_chat_button(shell, cx))
        .children(dm_button(shell, group, window, cx))
        .when(!shell.asks_age(), |d| {
            let (id, label) = ("toggle-pins", Key::PinsToggle);
            d.child(popout(Popout::Pins, id, IconName::MapPin, label))
        })
        .when(shell.offers_threads(cx), |d| {
            let (id, label) = ("toggle-threads", Key::ThreadsTitle);
            d.child(popout(Popout::Threads, id, IconName::MessageSquare, label))
        })
        .when(!shell.asks_age() && group.is_none(), |d| {
            let (id, on) = ("toggle-media", shell.open_media().is_some());
            let button = tool(id, IconName::Image, Key::MediaLabel, on);
            let button = button.on_click(move |window, cx| {
                me.update(cx, |s, cx| s.toggle_media(window, cx)).ok();
            });
            d.child(div().debug_selector(move || id.into()).child(button))
        });
    div()
        .min_w_0()
        // Short of room, the box narrows before the name is cut.
        .flex_shrink(100.)
        .flex()
        .items_center()
        .gap(px(4.))
        .child(search_box(shell, cx))
        .children(calls.into_iter().flatten())
        .when(open, |d| d.child(buttons))
}
