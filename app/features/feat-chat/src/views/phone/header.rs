//! The end of the channel's header on a phone (UI-270): the search, in a
//! direct message the button that calls, and a menu with the rest. After
//! J3vb/OwnCord (AGPL-3.0): `Client/src/features/messaging/chatHeaderOverflow.ts`.

use std::rc::Rc;

use gpui::{
    Context, Div, InteractiveElement as _, ParentElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _,
};
use owncord_ui::kit::{IconName, MenuItem};
use owncord_ui::{Button, Key, Text};

use crate::views::call_panel::{HeaderCall, call_header_button, video_call_item};
use crate::views::channel_tools::{self, call_chat_button, open_group};
use crate::views::probes::probe;
use crate::views::shell::ServerShell;

/// A button and its icon.
const BUTTON: (f32, f32) = (44., 18.);

pub(in crate::views) fn tools(
    shell: &ServerShell,
    window: &Window,
    cx: &Context<ServerShell>,
) -> Div {
    let group = open_group(shell, cx);
    let dm = (group.and(shell.open.as_ref())).map(|o| (o.session, o.channel));
    let call =
        dm.map(|dm| call_header_button(HeaderCall::Main, &shell.models, &shell.chat, dm, cx));
    let me = cx.entity().downgrade();
    let search = Button::tool(
        "header-search",
        IconName::Search,
        Text::new(Key::SearchLabel),
        BUTTON,
        cx,
    )
    .on_click({
        let me = me.clone();
        move |window, cx| {
            me.update(cx, |s, cx| s.focus_message_search(window, cx))
                .ok();
        }
    });
    let more = Button::tool(
        "header-more",
        IconName::Ellipsis,
        Text::new(Key::HeaderMore),
        BUTTON,
        cx,
    );
    let video = dm.and_then(|dm| video_call_item(&shell.models, &shell.chat, dm, cx));
    let rest = (channel_tools::tools(shell, group, window, cx).into_iter()).map(|tool| {
        let me = me.clone();
        MenuItem::new(Text::new(tool.label), move |window, cx| {
            me.update(cx, |s, cx| (tool.press)(s, window, cx)).ok();
        })
        .icon(tool.icon)
        .checked(tool.on)
    });
    let rows: Vec<MenuItem> = video.into_iter().chain(rest).collect();
    div()
        .flex_none()
        .ml_auto()
        .flex()
        .items_center()
        .child(
            div()
                .relative()
                .debug_selector(|| "header-search".into())
                .child(probe(shell.search_header.clone()))
                .child(search),
        )
        .children(call)
        .children(call_chat_button(shell, cx))
        .when(shell.open.is_some() && !rows.is_empty(), |d| {
            d.child(
                div()
                    .relative()
                    .debug_selector(|| "header-more".into())
                    .child(probe(Rc::clone(&shell.popout_buttons)))
                    .child(more.with_menu(rows)),
            )
        })
}
