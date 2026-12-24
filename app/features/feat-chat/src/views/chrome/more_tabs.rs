//! The button for the server tabs the bar has no room for, with their menu.

use gpui::{
    Context, Div, InteractiveElement as _, ParentElement as _, Styled as _, div,
    prelude::FluentBuilder as _, px,
};
use owncord_ui::chrome::TopBarControl as _;
use owncord_ui::kit::mention_pill;
use owncord_ui::{Button, ButtonKind, Ground, Key, MenuItem, Text, Theme, UserText, unread_mark};
use owncord_viewmodel::{ServerEntry, TabSlot};

use crate::views::server_folders::{all_mentions, folder_name, server_rows};
use crate::views::shell::ServerShell;

/// `overflow` is the places in `slots` that do not show; `None` when there is
/// nothing to offer.
pub(super) fn more_tabs(
    shell: &ServerShell,
    slots: &[TabSlot],
    entries: &[ServerEntry],
    overflow: Vec<usize>,
    cx: &mut Context<ServerShell>,
) -> Option<Div> {
    let t = *Theme::of(cx);
    let c = t.colors;
    let mentions = |slot: &TabSlot| -> u32 {
        let inside = slot.servers().iter().filter_map(|i| entries.get(*i));
        all_mentions(inside.map(|e| e.mentions))
    };
    // Only servers with a session can be opened from the menu.
    let hidden: Vec<(&TabSlot, Vec<MenuItem>)> = overflow
        .into_iter()
        .map(|at| {
            let inside = slots[at].servers().iter().map(|i| &entries[*i]);
            (&slots[at], server_rows(&shell.models, inside, cx))
        })
        .filter(|(_, rows)| !rows.is_empty())
        .collect();
    (!hidden.is_empty()).then(|| {
        let count = hidden.len();
        let sum = all_mentions(hidden.iter().map(|(slot, _)| mentions(slot)));
        let mut inside = hidden.iter().flat_map(|(slot, _)| slot.servers());
        let unread = sum == 0 && inside.any(|i| entries.get(*i).is_some_and(|e| e.unread));
        let items = hidden
            .into_iter()
            .flat_map(|(slot, rows)| match slot {
                TabSlot::Server(_) => rows,
                TabSlot::Folder(folder) => {
                    vec![MenuItem::user_submenu(
                        UserText::new(folder_name(folder)),
                        rows,
                    )]
                }
            })
            .collect();
        div()
            .debug_selector(|| "server-tabs-more".into())
            .top_bar_control()
            .relative()
            .flex_none()
            .child(
                (shell
                    .server_tabs
                    .row("server-tabs-more", cx)
                    .on_button(Button::new(
                        "server-tabs-more",
                        ButtonKind::Ghost,
                        Text::new(Key::TabsMore).arg("count", count.to_string()),
                    )))
                .with_menu(items),
            )
            .when(unread, |d| {
                let mark = unread_mark(&Ground::new(c.bg_tertiary), cx)
                    .top(px(1.))
                    .right(px(1.));
                d.child(mark.debug_selector(|| "server-tabs-more-unread".into()))
            })
            .when(sum > 0, |d| {
                d.child(
                    div()
                        .absolute()
                        .top(px(-4.))
                        .right(px(-4.))
                        .child(mention_pill(sum, cx)),
                )
            })
    })
}
