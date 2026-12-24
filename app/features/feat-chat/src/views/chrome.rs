//! The top bar and the bottom bar of option D (section 10.1).
//!
//! The server tabs follow `docs/design.md` UI-08 (shrink to icons, then a
//! `+N` menu); the search field is UI-09 (`super::search`). The DM tabs and
//! the Direct button are `super::direct` (UI-12).

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyView, App, Bounds, Context, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, SharedString, StatefulInteractiveElement as _, Styled as _, Window,
    div, prelude::FluentBuilder as _, px,
};
use owncord_client::types::SessionId;
use owncord_services::{Spot, member_picture};
use owncord_ui::Avatar;
use owncord_ui::chrome::{TopBar, TopBarControl as _};
use owncord_ui::kit::{IconName, context_menu, mention_pill, tooltip};
use owncord_ui::play_on_hover;
pub use owncord_ui::voice::{VoiceButton, VoiceButtons, voice_buttons};
use owncord_ui::{
    Button, ButtonKind, Ground, Key, MenuItem, ServerFace, Text, Theme, UserText, name_tooltip,
    name_width, unread_mark,
};
use owncord_viewmodel::{ConnectionBadge, Popout, TabItem, TabSlot};

use super::dm_bar::{probe, width_probe};
use super::own_status::status_menu;
use super::server_away;
use super::server_folders::{
    FolderLook, folder_extra, folder_name, folder_row, folder_tab, movable, server_rows, tab_slots,
};
use super::server_menu::{add_button, tab_items};
use super::shell::{Fold, ServerShell};
use super::status_menu::status_name;
use super::tabs::{Fitted, TabMode, TabSizes, fit_tabs};
use crate::actions::ToggleMembers;

fn badge_text(badge: ConnectionBadge) -> Key {
    match badge {
        ConnectionBadge::Connected => Key::Connected,
        ConnectionBadge::Connecting | ConnectionBadge::NeedsCertificate => Key::Connecting,
        ConnectionBadge::Reconnecting => Key::Reconnecting,
        ConnectionBadge::Ended => Key::SignedOut,
        ConnectionBadge::Offline => Key::Offline,
    }
}

/// Sizes of the server tabs (UI-08).
const TAB_ICON: f32 = 20.;
const TAB_PAD: f32 = 10.;
const TAB_GAP: f32 = 4.;
const TAB_NAME_MAX: f32 = 160.;
/// The + button after the tabs.
const TAB_ADD: f32 = 32.;
const TAB_SIZES: TabSizes = TabSizes {
    icon: TAB_ICON + 2. * TAB_PAD,
    more: 44.,
    gap: TAB_GAP,
};

/// The width of a tab with a name `text` wide, but for its icon.
fn tab_width(text: f32, mentions: u32) -> f32 {
    // The pill: 8 px gap, 16 px wide for one digit, wider for "42" or "99+".
    let badge = match mentions {
        0 => 0.,
        1..=9 => 24.,
        10..=99 => 30.,
        _ => 38.,
    };
    8. + text.min(TAB_NAME_MAX) + badge + 2. * TAB_PAD
}

/// The width left for the active tab when the others gave way to it;
/// `None` while every tab fits whole or nothing was measured yet.
fn active_room(fitted: &Fitted, room: f32) -> Option<f32> {
    let full = |m: &&Option<TabMode>| **m == Some(TabMode::Full);
    if room <= 0. || fitted.modes.iter().filter(full).count() != 1 {
        return None;
    }
    let mut left = room;
    for mode in &fitted.modes {
        if *mode == Some(TabMode::Icon) {
            left -= TAB_SIZES.icon + TAB_GAP;
        }
    }
    if !fitted.overflow().is_empty() {
        left -= TAB_SIZES.more + TAB_GAP;
    }
    Some(left.max(TAB_SIZES.icon))
}

/// Opens `session`'s server.
pub(super) fn open_server(
    models: &gpui::Entity<owncord_viewmodel::ViewModels>,
    session: SessionId,
    cx: &mut gpui::App,
) {
    let m = models.read(cx);
    let (servers, navigator) = (m.servers.clone(), m.navigator.clone());
    servers.update(cx, |s, cx| {
        if s.activate(session) {
            cx.notify();
        }
    });
    navigator.update(cx, |n, cx| {
        if n.open_server(session) {
            cx.notify();
        }
    });
}

/// The server tabs: they fit the width the bar had at the last frame.
fn server_tabs(
    shell: &ServerShell,
    window: &mut Window,
    cx: &mut Context<ServerShell>,
) -> impl IntoElement + use<> {
    let t = *Theme::of(cx);
    let c = t.colors;
    let servers = shell.models.read(cx).servers.read(cx).clone();
    let entries = servers.entries();
    let active_key = servers.active().map(|e| e.key.clone());
    let active = entries
        .iter()
        .position(|e| Some(&e.key) == active_key.as_ref());
    let slots = tab_slots(shell.models.read(cx), cx);
    let mentions = |slot: &TabSlot| -> u32 {
        let inside = slot.servers().iter().filter_map(|i| entries.get(*i));
        inside.map(|e| e.mentions).sum()
    };
    let name_of = |at: usize| SharedString::from(entries[at].name.to_string());
    let names: Vec<f32> = slots
        .iter()
        .map(|slot| {
            let name = match slot {
                TabSlot::Server(at) => name_of(*at),
                TabSlot::Folder(f) => folder_name(f),
            };
            let weight = window.text_style().font_weight;
            f32::from(name_width(&name, t.text.md, weight, window))
        })
        .collect();
    let widths: Vec<f32> = (slots.iter().zip(&names))
        .map(|(slot, name)| {
            let faces = match slot {
                TabSlot::Server(_) => TAB_ICON,
                TabSlot::Folder(f) => folder_extra(f, entries, active_key.as_ref()),
            };
            faces + tab_width(*name, mentions(slot))
        })
        .collect();
    let room = shell.tabs_width.get() - TAB_ADD - TAB_GAP;
    let active_slot = active.and_then(|a| slots.iter().position(|s| s.servers().contains(&a)));
    let fitted = fit_tabs(room, &widths, active_slot, TAB_SIZES);
    let active_max = active_room(&fitted, room);
    let me = cx.entity().downgrade();
    let add = add_button(shell, cx);
    let keys = &shell.server_tabs;
    keys.begin();
    let mut tabs = Vec::new();
    for (at, slot) in slots.iter().enumerate() {
        let Some(mode) = fitted.modes.get(at).copied().flatten() else {
            continue;
        };
        let narrowed = active_max.filter(|_| Some(at) == active_slot);
        let cut = mode == TabMode::Icon
            || names[at] > TAB_NAME_MAX
            || narrowed.is_some_and(|max| max < widths[at]);
        let i = match slot {
            TabSlot::Server(i) => *i,
            TabSlot::Folder(folder) => {
                let width = match mode {
                    TabMode::Full if Some(at) == active_slot => {
                        active_max.map_or(widths[at], |max| max.min(widths[at]))
                    }
                    TabMode::Full => widths[at],
                    TabMode::Icon => TAB_SIZES.icon,
                };
                let look = FolderLook {
                    mode,
                    width,
                    active,
                    cut,
                };
                tabs.push(folder_tab(shell, folder, &look, cx));
                continue;
            }
        };
        let e = &entries[i];
        let is_active = Some(i) == active;
        let name = name_of(i);
        let away = server_away::sign(e, active_key.as_ref());
        let group = SharedString::from(format!("server-tab-{i}"));
        let ground = Ground::new(if is_active {
            c.bg_primary
        } else {
            c.bg_tertiary
        });
        let ground = if is_active {
            ground
        } else {
            ground.hover(group.clone(), c.bg_hover)
        };
        let (models, session) = (shell.models.clone(), e.session);
        let key = e.key.to_string();
        let tab = (keys.row(key, cx).on(div().id(("server-tab", i)), cx))
            .debug_selector(move || format!("server-tab-{i}"))
            .top_bar_control()
            .group(group)
            .relative()
            .h_full()
            .px(px(TAB_PAD))
            .flex()
            .items_center()
            .gap(px(8.))
            .text_size(t.text.md)
            .cursor_pointer()
            .map(|d| {
                if is_active {
                    // Keeps its name, cut when there is no room for it.
                    d.when_some(active_max, |d, w| d.max_w(px(w)))
                        .bg(c.bg_primary)
                        .text_color(c.header_primary)
                        .child(
                            div()
                                .absolute()
                                .left_0()
                                .right_0()
                                .bottom_0()
                                .h(px(2.))
                                .bg(c.accent),
                        )
                } else {
                    let (text, over) = match away {
                        Some(_) => (c.text_faint, c.text_faint),
                        None => (c.text_muted, c.text_normal),
                    };
                    d.text_color(text)
                        .hover(move |s| s.bg(c.bg_hover).text_color(over))
                }
            })
            .when_some(session.filter(|_| !is_active), |d, s| {
                d.on_click(move |_, _, cx| open_server(&models, s, cx))
            })
            .child(
                ServerFace {
                    key: e.key.to_string().into(),
                    name: name.clone(),
                    size: TAB_ICON,
                    unread: e.unread && e.mentions == 0,
                    away,
                }
                .draw(&ground, cx),
            )
            .map(|d| match mode {
                TabMode::Full => d
                    .child(
                        div()
                            .min_w_0()
                            .max_w(px(TAB_NAME_MAX))
                            .truncate()
                            .child(name.clone()),
                    )
                    .when(e.mentions > 0, |d| d.child(mention_pill(e.mentions, cx))),
                TabMode::Icon => d.when(e.mentions > 0, |d| {
                    d.child(
                        div()
                            .absolute()
                            .top(px(4.))
                            .right(px(2.))
                            .child(mention_pill(e.mentions, cx)),
                    )
                }),
            })
            .when(cut || away.is_some(), |d| {
                let why = away.map(|_| server_away::why(e));
                d.tooltip(name_tooltip(name.clone(), why))
            });
        let key = SharedString::from(e.key.to_string());
        let item = TabItem::Server(Arc::clone(&e.key));
        let tab = movable(tab, item, key, name, shell, cx);
        let Some(session) = session else {
            tabs.push(tab.into_any_element());
            continue;
        };
        // A right click on a tab: its server's menu (UI-49).
        let (models, chat, me) = (shell.models.clone(), Rc::clone(&shell.chat), me.clone());
        tabs.push(
            context_menu(tab, move |cx| tab_items(&models, &chat, &me, session, cx))
                .into_any_element(),
        );
    }
    // Only servers with a session can be opened from the menu.
    let hidden: Vec<(&TabSlot, Vec<MenuItem>)> = fitted
        .overflow()
        .into_iter()
        .map(|at| {
            let inside = slots[at].servers().iter().map(|i| &entries[*i]);
            (&slots[at], server_rows(&shell.models, inside, cx))
        })
        .filter(|(_, rows)| !rows.is_empty())
        .collect();
    let more = (!hidden.is_empty()).then(|| {
        let count = hidden.len();
        let sum: u32 = hidden.iter().map(|(slot, _)| mentions(slot)).sum();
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
                (keys.row("server-tabs-more", cx).on_button(Button::new(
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
    });
    let shown = active_slot.map(|at| match &slots[at] {
        TabSlot::Server(i) => entries[*i].key.to_string().into(),
        TabSlot::Folder(folder) => folder_row(folder.id),
    });
    keys.end(shown.as_ref());
    div()
        .id("server-tabs")
        .on_key_down(cx.listener(|this, ev, window, cx| {
            if this.server_tabs.on_key(ev, window, cx) {
                cx.stop_propagation();
            }
        }))
        .debug_selector(|| "server-tabs".into())
        .relative()
        .flex_1()
        .min_w_0()
        .h_full()
        .flex()
        .items_center()
        .gap(px(TAB_GAP))
        .overflow_hidden()
        .child(width_probe(Rc::clone(&shell.tabs_width)))
        .children(tabs)
        .children(more)
        .child(add)
}

/// The merged top bar: server tabs, search, state, member toggle; the window
/// buttons come from the kit's title bar.
pub fn top_bar(
    shell: &ServerShell,
    window: &mut Window,
    cx: &mut Context<ServerShell>,
) -> impl IntoElement + use<> {
    let t = *Theme::of(cx);
    let c = t.colors;
    let servers = shell.models.read(cx).servers.read(cx).clone();
    let active = servers.active().cloned();
    let ended = active.as_ref().is_some_and(|e| e.ended.is_some());
    let badge = active
        .as_ref()
        .map_or(ConnectionBadge::Offline, |e| e.badge);
    let dot = match badge {
        ConnectionBadge::Connected => c.green,
        ConnectionBadge::Offline | ConnectionBadge::Ended => c.text_faint,
        _ => c.yellow,
    };
    let tabs = server_tabs(shell, window, cx);
    let narrow = ServerShell::fold(window) == Fold::Narrow;
    // The column shows the other person beside a 1:1 direct message.
    let toggle = if shell.dm_partner(cx).is_some() {
        Key::PersonPanelToggle
    } else {
        Key::MemberListToggle
    };
    let me = cx.entity().downgrade();
    let menu = cx.entity().downgrade();
    let bar = TopBar::new()
        .h(t.layout.top_bar_height)
        .bg(c.bg_tertiary)
        .border_color(c.bg_tertiary)
        .child(
            div()
                .flex_1()
                // The kit's bar takes its least width from what this holds;
                // a fixed width of 0 lets the tabs give way in a small
                // window instead of pushing the buttons out of it.
                .w_0()
                .min_w_0()
                .h_full()
                .flex()
                .items_center()
                .gap(t.space.s4)
                .when(narrow, |d| {
                    d.child(
                        div()
                            .debug_selector(|| "sidebar-menu".into())
                            .top_bar_control()
                            .child(
                                Button::icon(
                                    "sidebar-menu",
                                    IconName::Menu,
                                    Text::new(Key::ChannelsMenu),
                                )
                                .on_click(move |_, cx| {
                                    menu.update(cx, |s, cx| s.toggle_sidebar(cx)).ok();
                                }),
                            ),
                    )
                })
                .child(tabs),
        )
        .child(super::search::search_field(shell, window, cx))
        .children(owncord_ui::chrome::in_top_bar(cx))
        .child(
            div()
                .flex()
                .items_center()
                .gap(t.space.s3)
                .pr(t.space.s2)
                // Only while the chat is connected, as the current client.
                .when(badge == ConnectionBadge::Connected, |d| {
                    d.child(shell.ping.clone())
                })
                .child(
                    div()
                        .id("connection-state")
                        .flex()
                        .items_center()
                        .gap(t.space.s2)
                        .text_size(t.text.sm)
                        .text_color(c.text_muted)
                        .child(div().size(px(8.)).rounded_full().bg(dot))
                        // A narrow window needs the room for the tab; the
                        // ping beside it says "connected" there.
                        .when(!narrow || badge != ConnectionBadge::Connected, |d| {
                            d.child(Text::new(badge_text(badge)).resolve())
                        }),
                )
                .when(shell.open.is_some() && !ended, |d| {
                    d.child(popout_buttons(shell, cx))
                })
                .when(!ended, |d| {
                    d.child(
                        div()
                            .debug_selector(|| "toggle-members".into())
                            .top_bar_control()
                            .child(
                                Button::icon("toggle-members", IconName::Users, Text::new(toggle))
                                    .on_click(move |window, cx| {
                                        me.update(cx, |s, cx| {
                                            s.toggle_members(&ToggleMembers, window, cx)
                                        })
                                        .ok();
                                    }),
                            ),
                    )
                }),
        );
    div()
        .flex_none()
        .debug_selector(|| "top-bar".into())
        .child(bar)
}

/// The buttons that open the channel's pop-outs (UI-80) and its media window
/// (UI-98). The Threads button is there only where the channel has threads.
fn popout_buttons(shell: &ServerShell, cx: &Context<ServerShell>) -> impl IntoElement + use<> {
    let nav = shell.models.read(cx).navigator.read(cx);
    let me = cx.entity().downgrade();
    let button = |popout: Popout, id: &'static str, icon: IconName, label: Key| {
        let me = cx.entity().downgrade();
        div()
            .debug_selector(move || id.into())
            .top_bar_control()
            .child(
                Button::icon(id, icon, Text::new(label))
                    .selected(nav.popout_channel(popout).is_some())
                    .on_click(move |window, cx| {
                        me.update(cx, |s, cx| s.toggle_popout(popout, window, cx))
                            .ok();
                    }),
            )
    };
    div()
        .relative()
        .flex()
        .items_center()
        .gap(Theme::of(cx).space.s3)
        .child(probe(Rc::clone(&shell.popout_buttons)))
        .when(shell.offers_threads(cx), |d| {
            d.child(button(
                Popout::Threads,
                "toggle-threads",
                IconName::MessageSquare,
                Key::ThreadsTitle,
            ))
        })
        .when(!shell.asks_age(), |d| {
            d.child(
                div()
                    .debug_selector(|| "toggle-media".into())
                    .top_bar_control()
                    .child(
                        Button::icon("toggle-media", IconName::Image, Text::new(Key::MediaLabel))
                            .selected(shell.open_media().is_some())
                            .on_click(move |window, cx| {
                                me.update(cx, |s, cx| s.toggle_media(window, cx)).ok();
                            }),
                    ),
            )
            .child(button(
                Popout::Pins,
                "toggle-pins",
                IconName::Pin,
                Key::PinsToggle,
            ))
        })
}

/// What hovering over the user bar says: the `name` too when it, `wide` as it
/// is, does not fit its `room`.
fn user_tip(
    name: SharedString,
    wide: Pixels,
    room: Rc<Cell<Bounds<Pixels>>>,
) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    move |window, cx| {
        let hint = Text::new(Key::StatusChange).resolve();
        if wide > room.get().size.width {
            name_tooltip(name.clone(), Some(hint))(window, cx)
        } else {
            tooltip(hint)(window, cx)
        }
    }
}

/// The bottom bar: the user bar under the sidebar, then the DM tabs and the
/// Direct button (`super::direct`).
pub fn bottom_bar(
    shell: &ServerShell,
    fold: Fold,
    window: &Window,
    cx: &mut Context<ServerShell>,
) -> impl IntoElement + use<> {
    let t = *Theme::of(cx);
    let c = t.colors;
    let m = shell.models.read(cx);
    let servers = m.servers.read(cx).clone();
    let user: SharedString = servers
        .active()
        .and_then(|e| m.own_name(e, cx))
        .map(|n| SharedString::from(n.to_string()))
        .unwrap_or_default();
    let me = cx.entity().downgrade();
    let (mute, deafen, settings) = (me.clone(), me.clone(), me);
    let buttons = shell.voice_buttons(cx);
    let picture = servers
        .active()
        .and_then(|e| e.session.zip(e.user))
        .and_then(|(session, user)| {
            member_picture(
                shell.models.read(cx),
                session,
                user,
                Spot("user-bar", 0),
                cx,
            )
        });
    // How wide the name is and where it is drawn, for the tooltip.
    let wide = name_width(&user, t.text.md, FontWeight::SEMIBOLD, window);
    let room = Rc::default();
    let own = shell.own_presence(cx);
    let own_line: SharedString = own.custom.as_ref().map_or_else(
        || status_name(own.status),
        |c| SharedString::from(c.to_string()),
    );
    let card = |d: gpui::Div| {
        d.h_full()
            .rounded(t.radius.lg)
            .bg(c.bg_secondary)
            .border_1()
            .border_color(c.border)
    };
    div()
        .h(t.layout.bottom_bar_height)
        .flex_none()
        .flex()
        .items_center()
        .gap(t.space.s2)
        .p(t.space.s2)
        .child(owncord_ui::toast::above_here())
        .child(
            card(div())
                .debug_selector(|| "user-bar".into())
                .w(t.layout.sidebar_width)
                .flex_none()
                .px(t.space.s2)
                .flex()
                .items_center()
                .gap(t.space.s2)
                .relative()
                .child(
                    play_on_hover(
                        owncord_ui::pressable(div().id("user-identity"), cx),
                        &picture,
                    )
                    .debug_selector(|| "user-identity".into())
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .items_center()
                    .gap(t.space.s2)
                    .px(t.space.s1)
                    .rounded(t.radius.sm)
                    .cursor_pointer()
                    .hover(move |s| s.bg(c.bg_hover))
                    .tooltip(user_tip(user.clone(), wide, Rc::clone(&room)))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.toggle_status_menu(window, cx);
                    }))
                    .child(
                        Avatar::new(user.clone(), px(32.))
                            .picture(picture)
                            .status(own.status, c.bg_secondary),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .relative()
                            .child(probe(room))
                            .child(
                                div()
                                    .truncate()
                                    .text_size(t.text.md)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(c.header_primary)
                                    .child(user),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(t.text.xs)
                                    .text_color(c.text_muted)
                                    .child(own_line),
                            ),
                    ),
                )
                // The bar centres its children, a floating one too: the menu
                // hangs from a corner of its own.
                .when(shell.status_menu, |d| {
                    d.child(
                        div()
                            .absolute()
                            .top_0()
                            .left_0()
                            .child(status_menu(shell, window, cx)),
                    )
                })
                // Mic and deafen work in and out of a call (UI-14, D-59);
                // deafened shows the mic muted too, as the current client.
                .child(
                    div().debug_selector(|| "user-mute".into()).child(
                        Button::icon("user-mute", buttons.mic.icon, Text::new(buttons.mic.label))
                            .disabled(buttons.mic.disabled)
                            .on_click(move |_, cx| {
                                mute.update(cx, |s, cx| s.toggle_mute(cx)).ok();
                            }),
                    ),
                )
                .child(
                    div().debug_selector(|| "user-deafen".into()).child(
                        Button::icon(
                            "user-deafen",
                            buttons.deafen.icon,
                            Text::new(buttons.deafen.label),
                        )
                        .disabled(buttons.deafen.disabled)
                        .on_click(move |_, cx| {
                            deafen.update(cx, |s, cx| s.toggle_deafen(cx)).ok();
                        }),
                    ),
                )
                .child(
                    div().debug_selector(|| "user-settings".into()).child(
                        Button::icon(
                            "user-settings",
                            IconName::Settings,
                            Text::new(Key::Settings),
                        )
                        .on_click(move |_, cx| {
                            settings.update(cx, |s, cx| s.open_settings(cx)).ok();
                        }),
                    ),
                ),
        )
        // The sidebar's voice panel is hidden here (UI-10).
        .when(fold == Fold::Narrow, |d| d.child(shell.voice_strip.clone()))
        // The DM tabs and the Direct button fill the rest of the bar
        // (UI-12); the popup and panels open upward from it.
        .child(shell.dock().clone())
}
