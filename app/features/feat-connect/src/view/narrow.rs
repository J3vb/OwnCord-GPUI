//! The sign-in screen in a window where the saved servers and the form do
//! not fit side by side (UI-179): one page that scrolls, with the list
//! folded into one row over the form.

use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement as _, ParentElement as _,
    Pixels, StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _,
    px,
};
use owncord_client::SavedServer;
use owncord_ui::kit::{IconName, icon};
use owncord_ui::scroll_bar::{Bar, WithBar as _};
use owncord_ui::{Key, OcLogo, Text, Theme, UserText, pressable, sign_in, streamer};

use super::ConnectView;
use super::discover::under_tabs;

/// Under this width, that of a small window at 200 %, only what signs in
/// stays.
const SMALL: Pixels = px(480.);

/// How much the screen has beside each other.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Room {
    /// The list and the form.
    Wide,
    /// One of them.
    Narrow,
    /// The form, without the logo and how the servers are.
    Small,
}

impl Room {
    /// The room in `window`, whose size is that after zooming.
    pub(super) fn of(window: &Window) -> Self {
        if !sign_in::is_narrow(window) {
            Self::Wide
        } else if window.viewport_size().width < SMALL {
            Self::Small
        } else {
            Self::Narrow
        }
    }
}

/// The room around what a row of the list holds.
fn row(el: gpui::Stateful<gpui::Div>) -> gpui::Stateful<gpui::Div> {
    el.w_full()
        .pl(px(14.))
        .pr(px(12.))
        .py(px(9.))
        .flex()
        .items_center()
        .gap(px(12.))
}

impl ConnectView {
    /// Whether the folded list is open (tests).
    pub fn is_list_open(&self) -> bool {
        self.list_open
    }

    /// The parts of the page the keyboard is in (tests).
    pub fn focused_parts(&self, window: &Window, cx: &gpui::App) -> Vec<gpui::SharedString> {
        self.reveal.focused(window, cx)
    }

    /// The page: the way back, the list, `content` and what stands under it.
    pub(super) fn narrow_page(
        &self,
        room: Room,
        content: AnyElement,
        cx: &Context<Self>,
    ) -> AnyElement {
        let (x, y) = if room == Room::Small {
            (px(12.), px(8.))
        } else {
            (px(20.), px(12.))
        };
        let part = |id: &'static str, el: gpui::Div| self.reveal.part(id, el, cx);
        let back =
            (self.way_back_button(cx)).map(|b| part("back", b.px(px(0.)).pt(px(0.)).mb(px(12.))));
        let browsing = self.browsing();
        let import = (self.import_part(cx).filter(|_| !browsing)).map(|card| {
            // The card brings an edge of its own.
            part("import", div().mt(px(8.)).mx(px(-8.)).child(card))
        });
        let below = sign_in::below_form(cx).map(|v| part("below", div().child(v)));
        // Its row over the form has no room here.
        let settings = (room == Room::Small).then(|| {
            let button = self.settings_button(cx);
            part("settings", div().mt(px(8.)).flex().justify_center()).child(button)
        });
        let page = div()
            .px(x)
            .py(y)
            .flex()
            .flex_col()
            .children(back)
            .child(self.folded_list(room, cx))
            .children(import)
            .child(if room == Room::Small {
                div().h(px(8.))
            } else {
                part("logo", self.logo_row(cx))
            })
            .child(content)
            .children(settings)
            .children(below);
        div()
            .id("connect-panel")
            .debug_selector(|| "connect-panel".into())
            .size_full()
            .overflow_y_scroll()
            .child(page)
            .with_bar_of(self.reveal.scroll(), Bar::Page)
            .into_any_element()
    }

    /// The logo beside the name of the app, and its settings.
    fn logo_row(&self, cx: &Context<Self>) -> gpui::Div {
        div()
            .my(px(8.))
            .h(px(36.))
            .flex()
            .items_center()
            .gap(px(8.))
            .child(OcLogo::new(px(22.)))
            .child(
                div()
                    .flex_1()
                    .text_size(Theme::of(cx).text.between(18.))
                    .font_weight(FontWeight::BOLD)
                    .text_color(Theme::of(cx).colors.header_primary)
                    // Product name, never translated.
                    .child("OwnCord"),
            )
            .child(self.settings_button(cx))
    }

    /// The box with the row that names the picked server and, once opened,
    /// the other ones.
    fn folded_list(&self, room: Room, cx: &Context<Self>) -> gpui::Div {
        let t = *Theme::of(cx);
        let c = t.colors;
        let frame = div()
            .debug_selector(|| "server-panel".into())
            .rounded(t.radius.md)
            .border_1()
            .border_color(c.border)
            .bg(c.bg_secondary)
            .overflow_hidden()
            .children(self.server_tabs(cx).map(|tabs| {
                let head = under_tabs(div().px(px(12.)), cx);
                self.reveal.part("tabs", head, cx).child(tabs)
            }));
        if self.browsing() {
            let bar = self.reveal.part("discover-bar", self.filter_bar(cx), cx);
            let foot = self.reveal.part("discover-foot", self.listed_foot(cx), cx);
            return frame.child(bar).child(self.card_column(cx)).child(foot);
        }
        let add = |cx: &Context<Self>| self.add_button(cx).leading_icon(IconName::Plus);
        if self.servers.is_empty() {
            let line = row(div().id("servers-none"))
                .text_size(t.text.md)
                .text_color(c.text_muted)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(Text::new(Key::ServersNone).resolve()),
                )
                .child(div().flex_none().child(add(cx)));
            let link = (self.import_link(cx)).map(|link| div().pb(px(10.)).child(link));
            let empty = div().child(line).children(link);
            return frame.child(self.reveal.part("add-server", empty, cx));
        }
        let picked = |s: &&SavedServer| self.selected.as_deref() == Some(s.key.as_str());
        let head = self.reveal.part("server-fold", div(), cx);
        let frame = frame.child(head.child(self.fold_row(room, cx)));
        if !self.list_open {
            return frame;
        }
        let others: Vec<_> = self.servers.iter().filter(|s| !picked(s)).collect();
        let rows: Vec<_> = others
            .into_iter()
            .map(|s| {
                let part = self.reveal.part(format!("server-{}", s.key), div(), cx);
                part.child(self.other_row(s, room, cx))
            })
            .collect();
        let foot = div()
            .px(px(12.))
            .py(px(10.))
            .border_t_1()
            .border_color(c.border)
            .child(add(cx).full_width())
            .children(self.import_link(cx));
        frame
            .children(rows)
            .child(self.reveal.part("add-server", foot, cx))
    }

    /// The row that stands for the list; a click opens and folds it.
    fn fold_row(&self, room: Room, cx: &Context<Self>) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let open = self.list_open;
        let picked = (self.servers.iter()).find(|s| self.selected.as_deref() == Some(&*s.key));
        let more = self.servers.len() - usize::from(picked.is_some());
        let side = match more {
            _ if open => Some(Text::new(Key::ServersHide)),
            0 => None,
            n if picked.is_none() => Some(Text::new(Key::ServersSaved).arg("count", n.to_string())),
            1 => Some(Text::new(Key::ServersMoreOne)),
            n => Some(Text::new(Key::ServersMore).arg("count", n.to_string())),
        };
        let what = match picked {
            Some(server) => self.server_lines(server, room, cx),
            None => {
                let glyph = icon(IconName::Server).size(px(18.));
                vec![
                    div()
                        .flex_none()
                        .size(icon_size(room))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(c.text_muted)
                        .child(glyph)
                        .into_any_element(),
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(t.text.between(15.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(c.header_primary)
                        .child(Text::new(Key::ServersHeading).resolve())
                        .into_any_element(),
                ]
            }
        };
        let chevron = if open {
            IconName::ChevronUp
        } else {
            IconName::ChevronDown
        };
        pressable(row(div().id("server-fold")), cx)
            .debug_selector(|| "server-fold".into())
            .relative()
            .cursor_pointer()
            .map(|d| {
                if open {
                    d.bg(c.bg_active)
                } else {
                    d.hover(move |s| s.bg(c.bg_hover))
                }
            })
            .when(open && picked.is_some(), |d| {
                d.child(
                    div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .bottom_0()
                        .w(px(3.))
                        .bg(c.accent),
                )
            })
            .children(what)
            .children(side.filter(|_| room != Room::Small).map(|side| {
                div()
                    .debug_selector(|| "server-fold-side".into())
                    .flex_none()
                    .text_size(t.text.sm)
                    .text_color(c.text_muted)
                    .child(side.resolve())
            }))
            .children(picked.filter(|_| open).map(|server| {
                div()
                    .debug_selector(|| "server-fold-menu".into())
                    .flex_none()
                    .child(self.row_menu(server, cx))
            }))
            .child(icon(chevron).size(px(18.)).text_color(c.text_normal))
            .on_click(cx.listener(|v, _, _, cx| {
                v.list_open = !v.list_open;
                cx.notify();
            }))
            .into_any_element()
    }

    /// A server of the opened list, with its menu.
    fn other_row(&self, server: &SavedServer, room: Room, cx: &Context<Self>) -> AnyElement {
        let c = Theme::of(cx).colors;
        let id = gpui::SharedString::from(format!("server-{}", server.key));
        let key = server.key.clone();
        pressable(row(div().id(id.clone())), cx)
            .debug_selector(move || id.to_string())
            .cursor_pointer()
            .hover(move |s| s.bg(c.bg_hover))
            .on_click(cx.listener(move |v, _, window, cx| v.click_server(&key, window, cx)))
            .children(self.server_lines(server, room, cx))
            .child(self.row_menu(server, cx))
            .into_any_element()
    }

    /// The icon of a server, its name and the line under it.
    fn server_lines(
        &self,
        server: &SavedServer,
        room: Room,
        cx: &Context<Self>,
    ) -> Vec<AnyElement> {
        let t = *Theme::of(cx);
        let c = t.colors;
        let (dot, health, color) = self.row_health(server, cx);
        let health = health.filter(|_| room != Room::Small);
        let address = streamer::cover(UserText::new(server.address.clone()).0, cx);
        let key = server.key.clone();
        let lines = div()
            .flex_1()
            .min_w_0()
            .child(
                div()
                    .truncate()
                    .text_size(t.text.between(15.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(c.header_primary)
                    .child(Self::row_name(server, cx)),
            )
            .child(
                div()
                    .flex()
                    .text_size(t.text.sm)
                    .text_color(c.text_muted)
                    .child(div().min_w_0().truncate().child(address))
                    .children(health.map(|line| {
                        div()
                            .debug_selector(move || format!("health-{key}"))
                            .flex_none()
                            .flex()
                            .child("\u{A0}\u{B7}\u{A0}")
                            .child(div().text_color(color).child(line))
                    })),
            );
        vec![
            Self::row_icon(server, icon_size(room), dot, cx).into_any_element(),
            lines.into_any_element(),
        ]
    }
}

fn icon_size(room: Room) -> Pixels {
    if room == Room::Small {
        px(30.)
    } else {
        px(34.)
    }
}
