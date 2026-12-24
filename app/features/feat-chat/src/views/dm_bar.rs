//! The DM dock's elements: a tab, the "+N" button and its menu and the Direct
//! button (UI-12); the Direct panel is in `super::dm_panel`. Layout and data are in `super::dm_data`;
//! the dock's state and actions in `super::direct`.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyElement, App, Bounds, Context, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, SharedString, StatefulInteractiveElement as _, Styled as _, canvas,
    div, prelude::FluentBuilder as _, px,
};
use owncord_client::types::ChannelId;
use owncord_services::{Spot, avatar_picture};
use owncord_ui::Avatar;
use owncord_ui::kit::{IconName, icon};
use owncord_ui::scroll_bar::{Bar, WithBar as _};
use owncord_ui::{AvatarPicture, play_on_hover};
use owncord_ui::{Key, Text, Theme};
use owncord_viewmodel::CallMark;

use super::direct::DirectDock;
use super::dm_data::{
    ChatLine, DIRECT_ICON_W, DIRECT_W, MORE_MENU_W, MORE_W, Pill, TAB_W, more_right,
};

/// The colour of a conversation's name: quiet while it is muted.
pub(super) fn title_color(line: &ChatLine, cx: &App) -> gpui::Hsla {
    let c = Theme::of(cx).colors;
    if line.quiet() {
        c.text_muted
    } else {
        c.header_primary
    }
}

/// The pill of an unread count; "99+" over 99.
pub(super) fn count_pill(count: u32, pill: Pill, cx: &App) -> gpui::Div {
    let t = Theme::of(cx);
    let (fill, ink) = match pill {
        Pill::Mention => (t.colors.danger_fill, t.colors.on_fill),
        Pill::Unread => (t.colors.accent, t.colors.on_accent),
        Pill::Muted => (t.colors.text_faint, t.colors.bg_tertiary),
    };
    div()
        .flex_none()
        .min_w(px(18.))
        .h(px(18.))
        .px(px(5.))
        .rounded_full()
        .bg(fill)
        .flex()
        .items_center()
        .justify_center()
        .text_size(t.text.xxs)
        .font_weight(FontWeight::BOLD)
        .text_color(ink)
        .child(if count > 99 {
            Text::new(Key::CountOver99).resolve()
        } else {
            SharedString::from(count.to_string())
        })
}

/// The pictures of a conversation in the list `place`: the other person's
/// or the group's icon, or those of two people of a group.
pub(super) struct DmPictures([Option<AvatarPicture>; 2]);

impl DmPictures {
    pub(super) fn of(line: &ChatLine, place: [&'static str; 2]) -> Self {
        let id = line.id.get();
        let [first, second] = place.map(|p| Spot(p, id));
        let picture = |avatar: &str, spot| avatar_picture(line.session, avatar, spot);
        Self(match &line.faces {
            Some([back, front]) => [picture(&back.1, first), picture(&front.1, second)],
            None => [picture(&line.avatar, first), None],
        })
    }

    /// Those there are, for the row's hover.
    pub(super) fn all(&self) -> impl Iterator<Item = &AvatarPicture> {
        self.0.iter().flatten()
    }
}

/// A conversation's picture: the other person with their presence, the
/// group's icon, or two people of a group.
pub(super) fn dm_face(
    line: &ChatLine,
    pictures: DmPictures,
    size: gpui::Pixels,
    surface: gpui::Hsla,
) -> AnyElement {
    let [first, second] = pictures.0;
    let Some([back, front]) = &line.faces else {
        let face = Avatar::new(line.avatar_name.clone(), size).picture(first);
        return if line.members.is_some() {
            face.into_any_element()
        } else {
            face.status(line.status, surface).into_any_element()
        };
    };
    let small = size * 0.64;
    div()
        .relative()
        .flex_none()
        .size(size)
        .child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .child(Avatar::new(back.0.clone(), small).picture(first)),
        )
        .child(
            div().absolute().bottom_0().right_0().child(
                Avatar::new(front.0.clone(), small)
                    .picture(second)
                    .ring(surface),
            ),
        )
        .into_any_element()
}

impl DirectDock {
    pub(super) fn tab(
        &self,
        ix: usize,
        line: &ChatLine,
        shown: bool,
        ring: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let id = line.id;
        let group = SharedString::from(format!("dm-tab-{ix}"));
        let pictures = DmPictures::of(line, ["dm-tab", "dm-tab-2"]);
        let tab = play_on_hover(div().id(("dm-tab", ix)), pictures.all())
            .group(group.clone())
            .debug_selector(move || format!("dm-tab-{ix}"))
            .relative()
            .flex_none()
            .w(px(TAB_W))
            .h_full()
            .px(t.space.s2)
            .flex()
            .items_center()
            .gap(t.space.s2)
            .rounded(t.radius.lg)
            .bg(c.bg_secondary)
            .cursor_pointer()
            .hover(move |s| s.bg(c.bg_hover))
            .on_click(cx.listener(move |this, _, _, cx| this.click_tab(id, cx)))
            .on_aux_click(cx.listener(move |this, ev: &gpui::ClickEvent, _, cx| {
                if ev.is_middle_click() {
                    this.close_tab(id, cx);
                }
            }))
            .child(owncord_ui::edge(
                if ring { c.focus_ring } else { c.border },
                t.radius.lg,
            ))
            .child(tab_probe(Rc::clone(&self.tab_bounds)))
            .child(dm_face(line, pictures, px(28.), c.bg_secondary))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .truncate()
                            .text_size(t.text.sm)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(title_color(line, cx))
                            .child(line.title.clone()),
                    )
                    .child(sub_line(line, cx)),
            )
            .when(line.count > 0, |d| {
                d.child(count_pill(line.count, line.pill(), cx))
            })
            .when(shown, |d| {
                d.child(
                    div()
                        .debug_selector(move || format!("dm-tab-shown-{ix}"))
                        .absolute()
                        .left(t.space.s2)
                        .right(t.space.s2)
                        .bottom_0()
                        .h(px(2.))
                        .bg(c.accent),
                )
            })
            .child(
                div()
                    .id(("dm-tab-close", ix))
                    .debug_selector(move || format!("dm-tab-close-{ix}"))
                    .absolute()
                    .top(px(-6.))
                    .right(px(-6.))
                    .size(px(18.))
                    .rounded_full()
                    .bg(c.bg_active)
                    .border_1()
                    .border_color(c.border)
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(c.text_normal)
                    .cursor_pointer()
                    .opacity(0.)
                    .group_hover(group, |s| s.opacity(1.))
                    .tooltip(owncord_ui::kit::tooltip(
                        Text::new(Key::DmCloseTab).resolve(),
                    ))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.close_tab(id, cx);
                    }))
                    .child(icon(IconName::X).size(px(10.))),
            );
        // A right click on a tab: its DM's menu (D-133).
        let (models, shell) = (self.models.clone(), self.shell.clone());
        owncord_ui::kit::context_menu(tab, move |cx| {
            super::group_dm::dm_menu_items(&models, &shell, id, cx)
        })
        .into_any_element()
    }

    /// The "+N" button and, when open, its menu.
    pub(super) fn more(&self, hidden: &[ChatLine], cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        // A mute hides messages, never a mention.
        let any_unread = (hidden.iter()).any(|l| l.mentions > 0 || (l.count > 0 && !l.muted));
        let bounds = Rc::clone(&self.more_bounds);
        owncord_ui::pressable(div().id("dm-tabs-more"), cx)
            .debug_selector(|| "dm-tabs-more".into())
            .relative()
            .flex_none()
            .w(px(MORE_W))
            .h_full()
            .flex()
            .items_center()
            .justify_center()
            .rounded(t.radius.lg)
            .bg(c.bg_secondary)
            .border_1()
            .border_color(c.border)
            .text_size(t.text.md)
            .text_color(c.text_normal)
            .cursor_pointer()
            .hover(move |s| s.bg(c.bg_hover))
            .tooltip(owncord_ui::kit::tooltip(
                Text::new(Key::DmHiddenTabs).resolve(),
            ))
            .on_click(cx.listener(|this, _, _, cx| {
                this.more_open = !this.more_open;
                if this.more_open {
                    this.nav_update(cx, |n| {
                        let was = n.direct_open();
                        if was {
                            n.toggle_direct();
                        }
                        was
                    });
                }
                cx.notify();
            }))
            .child(probe(bounds))
            .child(
                Text::new(Key::TabsMore)
                    .arg("count", hidden.len().to_string())
                    .resolve(),
            )
            .when(any_unread, |d| {
                d.child(
                    div()
                        .debug_selector(|| "dm-tabs-more-dot".into())
                        .absolute()
                        .top(px(-3.))
                        .right(px(-3.))
                        .size(px(10.))
                        .rounded_full()
                        .border_1()
                        .border_color(c.bg_tertiary)
                        .bg(c.red),
                )
            })
            .into_any_element()
    }

    pub(super) fn more_menu(
        &self,
        hidden: &[ChatLine],
        bottom: Pixels,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let ids: Vec<ChannelId> = hidden.iter().map(|l| l.id).collect();
        let rows = hidden.iter().enumerate().map(|(i, line)| {
            let id = line.id;
            let group = SharedString::from(format!("dm-more-row-{i}"));
            let pictures = DmPictures::of(line, ["dm-more", "dm-more-2"]);
            play_on_hover(
                owncord_ui::pressable(div().id(("dm-more-row", i)), cx),
                pictures.all(),
            )
            .group(group.clone())
            .debug_selector(move || format!("dm-more-row-{i}"))
            .flex_none()
            .h(px(48.))
            .px(t.space.s2)
            .flex()
            .items_center()
            .gap(t.space.s2)
            .rounded(t.radius.sm)
            .cursor_pointer()
            .hover(move |s| s.bg(c.bg_hover))
            .on_click(cx.listener(move |this, _, _, cx| this.pick_hidden(id, cx)))
            .child(dm_face(line, pictures, px(28.), c.bg_secondary))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .truncate()
                            .text_size(t.text.sm)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(title_color(line, cx))
                            .child(line.title.clone()),
                    )
                    .child(sub_line(line, cx)),
            )
            .when(line.count > 0, |d| {
                d.child(count_pill(line.count, line.pill(), cx))
            })
            .child(
                owncord_ui::pressable(div().id(("dm-more-close", i)), cx)
                    .debug_selector(move || format!("dm-more-close-{i}"))
                    .flex_none()
                    .size(px(20.))
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(c.text_muted)
                    .hover(move |s| s.bg(c.bg_active).text_color(c.text_normal))
                    .tooltip(owncord_ui::kit::tooltip(
                        Text::new(Key::DmCloseTab).resolve(),
                    ))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.close_tab(id, cx);
                    }))
                    .child(icon(IconName::X).size(px(12.))),
            )
        });
        div()
            .id("dm-more-menu")
            .debug_selector(|| "dm-more-menu".into())
            .occlude()
            .absolute()
            .bottom(bottom)
            .right(px(more_right()))
            .w(px(MORE_MENU_W))
            .p(t.space.s2)
            .flex()
            .flex_col()
            .rounded(t.radius.lg)
            .bg(c.bg_secondary)
            .border_1()
            .border_color(c.border)
            .shadow_lg()
            .on_mouse_down_out(cx.listener(|this, ev, _, cx| this.press_outside_more(ev, cx)))
            .child(probe(Rc::clone(&self.menu_bounds)))
            .child(
                div()
                    .id("dm-more-list")
                    .max_h(px(320.))
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .children(rows)
                    .with_bar(Bar::List),
            )
            .child(div().h(px(1.)).my(t.space.s1).bg(c.border))
            .child(
                owncord_ui::pressable(div().id("dm-more-close-all"), cx)
                    .debug_selector(|| "dm-more-close-all".into())
                    .h(px(32.))
                    .px(t.space.s2)
                    .flex()
                    .items_center()
                    .rounded(t.radius.sm)
                    .text_size(t.text.sm)
                    .text_color(c.text_danger)
                    .cursor_pointer()
                    .hover(move |s| s.bg(c.bg_hover))
                    .on_click(cx.listener(move |this, _, _, cx| this.close_hidden(&ids, cx)))
                    .child(Text::new(Key::DmCloseThese).resolve()),
            )
            .into_any_element()
    }

    /// `small`: only the icon, with its name on hover.
    pub(super) fn direct_button(
        &self,
        (open, small): (bool, bool),
        (any_unread, mentions): (bool, u32),
        requests: usize,
        ringing: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let bounds = Rc::clone(&self.direct_bounds);
        // The one number is the DM mentions plus the waiting message
        // requests (the current client's `directButton.ts` adds the requests
        // to the DM count); red while a mention is in it. Plain unread
        // messages stay a dot, which a number replaces (D-136).
        let number = mentions.saturating_add(u32::try_from(requests).unwrap_or(u32::MAX));
        let tone = if mentions > 0 {
            Pill::Mention
        } else {
            Pill::Unread
        };
        owncord_ui::pressable(div().id("direct-button"), cx)
            .debug_selector(|| "direct-button".into())
            .relative()
            .flex_none()
            .w(px(if small { DIRECT_ICON_W } else { DIRECT_W }))
            .h_full()
            .flex()
            .items_center()
            .justify_center()
            .gap(t.space.s2)
            .rounded(t.radius.lg)
            .bg(if open { c.bg_active } else { c.bg_secondary })
            .text_size(t.text.md)
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(if ringing {
                c.text_positive
            } else {
                c.header_primary
            })
            .cursor_pointer()
            .hover(move |s| s.bg(c.bg_hover))
            .on_click(cx.listener(|this, _, _, cx| this.toggle_direct(cx)))
            .child(owncord_ui::edge(
                if ringing { c.green } else { c.border },
                t.radius.lg,
            ))
            .child(probe(bounds))
            .when(ringing, |d| {
                d.child(div().debug_selector(|| "direct-button-ringing".into()))
            })
            .child(
                icon(if ringing {
                    IconName::PhoneIncoming
                } else {
                    IconName::MessageSquare
                })
                .size(px(16.)),
            )
            .map(|d| {
                let name = Text::new(Key::Direct).resolve();
                if small {
                    d.tooltip(owncord_ui::kit::tooltip(name))
                } else {
                    d.child(name)
                }
            })
            .when(number > 0, |d| {
                d.child(
                    div()
                        .debug_selector(|| "direct-badge".into())
                        .absolute()
                        .top(px(-6.))
                        .right(px(-6.))
                        .child(count_pill(number, tone, cx)),
                )
            })
            .when(number == 0 && any_unread, |d| {
                d.child(
                    div()
                        .debug_selector(|| "direct-dot".into())
                        .absolute()
                        .top(px(-3.))
                        .right(px(-3.))
                        .size(px(10.))
                        .rounded_full()
                        .border_1()
                        .border_color(c.bg_tertiary)
                        .bg(c.red),
                )
            })
            .into_any_element()
    }
}

/// The second line of a tab, a row or a menu entry: its call, "typing…"
/// while someone types, else the last line.
pub(super) fn sub_line(line: &ChatLine, cx: &App) -> gpui::Div {
    let t = Theme::of(cx);
    if let Some(call) = line.call {
        let (glyph, words) = match call {
            CallMark::Incoming => (IconName::PhoneIncoming, Key::DmMarkIncoming),
            CallMark::Calling => (IconName::Phone, Key::CallCallingShort),
            CallMark::InCall => (IconName::Phone, Key::DmMarkInCall),
        };
        let id = line.id;
        return div()
            .debug_selector(move || format!("dm-call-mark-{id}"))
            .flex()
            .items_center()
            .gap(px(4.))
            .text_size(t.text.xs)
            .text_color(t.colors.text_positive)
            .child(icon(glyph).size(px(11.)).flex_none())
            .child(div().truncate().child(Text::new(words).resolve()));
    }
    let typing = line.typing;
    div()
        .truncate()
        .text_size(t.text.xs)
        .text_color(if typing {
            t.colors.text_link
        } else {
            t.colors.text_muted
        })
        .child(if typing {
            Text::new(Key::DmTyping).resolve()
        } else {
            line.preview.clone()
        })
}

/// An invisible element that records its bounds in `cell` each frame.
pub(super) fn probe(cell: Rc<Cell<Bounds<Pixels>>>) -> impl IntoElement {
    // `top_0` and `left_0`: without them an absolute child starts inside
    // its parent's border and padding, short of the parent's own bounds.
    canvas(move |bounds, _, _| cell.set(bounds), |_, (), _, _| {})
        .absolute()
        .top_0()
        .left_0()
        .size_full()
}

/// An invisible element that keeps its width in `cell`: the view it is in,
/// fitted to it, is drawn again when it changes.
pub(super) fn width_probe(cell: Rc<Cell<f32>>) -> impl IntoElement {
    canvas(
        move |bounds, window, cx| {
            let w = f32::from(bounds.size.width);
            if (cell.get() - w).abs() > 0.5 {
                cell.set(w);
                let view = window.current_view();
                // A frame asked for while this one is drawn is lost (G-583).
                window.defer(cx, move |_, cx| cx.notify(view));
            }
        },
        |_, (), _, _| {},
    )
    .absolute()
    .size_full()
}

/// An invisible element that adds the tab's bounds, and the 6 px its x
/// sticks out by, to the strip `cell` holds each frame.
fn tab_probe(cell: Rc<Cell<Option<Bounds<Pixels>>>>) -> impl IntoElement {
    canvas(
        move |bounds, _, _| {
            let mut b = bounds;
            b.origin -= gpui::point(px(6.), px(6.));
            b.size = b.size + gpui::size(px(12.), px(12.));
            cell.set(Some(cell.get().map_or(b, |c| c.union(&b))));
        },
        |_, (), _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}
