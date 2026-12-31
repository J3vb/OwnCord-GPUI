//! The wide sign-in screen's saved servers: a table with a row per server,
//! the picked one's facts and a bar along the bottom (J3vb/OwnCord
//! `Client/src/styles/app/deck-login.css` and
//! `Client/src/features/connection/deckServerBrowser.ts`).

use gpui::{
    AnyElement, App, Context, Div, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px,
};
use owncord_client::{SavedServer, ServerHealth};
use owncord_ui::fonts::mono_font;
use owncord_ui::kit::tooltip;
use owncord_ui::scroll_bar::{Bar, WithBar as _};
use owncord_ui::{Key, ServerIcon, Text, Theme, UserText, pressable, streamer, time_text};
use owncord_viewmodel::{local_time, today};

use super::{ConnectView, SLOW_ANSWER};

/// From this window width the table has room for user and last connected.
const ALL_COLUMNS: f32 = 1100.;
/// The icon, ping and row menu columns.
const ICON: f32 = 24.;
const PING: f32 = 112.;
const MENU: f32 = 58.;

/// A column that takes `grow` shares of the room.
fn share(grow: f32) -> Div {
    let mut column = div().flex_basis(px(0.)).min_w_0();
    column.style().flex_grow = Some(grow);
    column
}

/// The row the columns stand in, under a line.
fn columns(el: Div, cx: &App) -> Div {
    el.px(px(12.))
        .flex()
        .items_center()
        .gap(px(8.))
        .border_b_1()
        .border_color(Theme::of(cx).colors.border)
}

/// A column or fact name: small bold capitals.
fn caption(key: Key, cx: &App) -> Div {
    let t = Theme::of(cx);
    div()
        .text_size(t.text.xxs)
        .font_weight(FontWeight::BOLD)
        .text_color(t.colors.text_muted)
        .child(Text::new(key).resolve().to_uppercase())
}

fn dot(color: Hsla) -> Div {
    div().flex_none().size(px(8.)).rounded_full().bg(color)
}

/// Whether the server answered, `None` while that is not known.
fn answered(health: Option<&ServerHealth>) -> Option<bool> {
    health.map(|h| *h != ServerHealth::Unreachable)
}

/// The words of the Status fact.
fn status_text(health: Option<&ServerHealth>) -> SharedString {
    let key = match health {
        None => Key::DeckChecking,
        Some(ServerHealth::Unreachable) => Key::ServerUnreachable,
        Some(ServerHealth::Up { latency, .. }) if *latency >= SLOW_ANSWER => Key::DeckSlow,
        Some(_) => Key::DeckReachable,
    };
    let status = Text::new(key).resolve();
    match health {
        Some(ServerHealth::Up { latency, .. }) => Text::new(Key::DeckPingStatus)
            .arg("status", status.to_string())
            .arg("ms", latency.as_millis().to_string())
            .resolve(),
        _ => status,
    }
}

/// The `key` sentence that names `server`: dots take the place of an address
/// while streaming.
fn naming(key: Key, server: &SavedServer, cx: &App) -> Text {
    let name = streamer::server_text(&server.key, server.shown_name(), cx);
    Text::new(key).arg("name", name.to_string())
}

fn compatibility(health: Option<&ServerHealth>) -> Key {
    match health {
        Some(ServerHealth::Up { .. }) => Key::DeckCompatible,
        Some(ServerHealth::NeedsAppUpdate) => Key::DeckNeedsAppUpdate,
        Some(ServerHealth::NeedsServerUpdate) => Key::DeckNeedsServerUpdate,
        _ => Key::DeckUnknown,
    }
}

impl ConnectView {
    /// When somebody last signed in on `server`, as times are written
    /// everywhere.
    fn last_time(&self, server: &SavedServer, cx: &App) -> Option<SharedString> {
        let m = self.models.read(cx);
        let tz = m.tz();
        let at = local_time(server.last_connected?, tz)?;
        Some(time_text(m.times.read(cx).time_label(at, today(tz))))
    }

    /// The bordered panel: column names, a row per server, the picked
    /// server's facts and Add Server at the foot.
    pub(super) fn server_panel(&self, window: &Window, cx: &Context<Self>) -> Div {
        let t = *Theme::of(cx);
        let c = t.colors;
        let all = f32::from(window.viewport_size().width) >= ALL_COLUMNS;
        let card = self.import_part(cx);
        let empty = self.servers.is_empty() && card.is_none();
        let head = columns(div(), cx)
            .min_h(px(30.))
            .child(div().flex_none().w(px(ICON)))
            .child(share(1.4).child(caption(Key::DeckName, cx)))
            .child(share(1.2).child(caption(Key::DeckAddress, cx)))
            .child(
                div()
                    .flex_none()
                    .w(px(PING))
                    .child(caption(Key::DeckPing, cx)),
            )
            .when(all, |d| {
                d.child(share(0.8).child(caption(Key::DeckUser, cx)))
                    .child(share(1.).child(caption(Key::DeckLastConnected, cx)))
            })
            .child(div().flex_none().w(px(MENU)));
        let rows = self.servers.iter().map(|s| self.table_row(s, all, cx));
        let picked = (self.servers.iter())
            .find(|s| self.selected.as_deref() == Some(s.key.as_str()))
            .or_else(|| self.servers.first());
        let list = div()
            .id("server-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .children(card)
            .children(rows)
            .when(empty, |d| {
                d.child(
                    div()
                        .px(px(12.))
                        .py(px(8.))
                        .text_size(t.text.sm)
                        .text_color(c.text_muted)
                        .child(Text::new(Key::ServersEmpty).resolve()),
                )
            })
            .children(picked.map(|s| self.facts(s, cx)))
            .with_bar(Bar::List);
        let add = {
            let me = cx.entity().downgrade();
            let busy = self.flow.is_busy();
            pressable(div().id("add-server"), cx)
                .debug_selector(|| "add-server".into())
                .h(px(40.))
                .flex()
                .items_center()
                .justify_center()
                .text_size(t.text.sm)
                .text_color(c.text_muted)
                .when(busy, |d| d.opacity(0.5))
                .when(!busy, |d| {
                    d.cursor_pointer()
                        .hover(move |s| s.bg(c.bg_hover).text_color(c.text_normal))
                        .on_click(move |_, window, cx| {
                            me.update(cx, |v, cx| v.open_add_server(window, cx)).ok();
                        })
                })
                .child(Text::new(Key::ServersAddRow).resolve())
        };
        div()
            .debug_selector(|| "server-panel".into())
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded(t.radius.sm)
            .border_1()
            .border_color(c.border)
            .bg(c.bg_secondary)
            .children(self.way_back_button(cx))
            .child(
                div()
                    .min_h(px(40.))
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .border_b_1()
                    .border_color(c.border)
                    .text_size(t.text.xs)
                    .font_weight(FontWeight::BOLD)
                    .text_color(c.text_muted)
                    .child(Text::new(Key::ServersHeading).resolve().to_uppercase()),
            )
            .child(head)
            .child(list)
            .child(
                div()
                    .border_t_1()
                    .border_color(c.border)
                    .child(add)
                    .children(self.import_link(cx)),
            )
    }

    /// The name, and under it the online count and whether the server signs
    /// in by itself.
    fn name_cell(&self, server: &SavedServer, cx: &App) -> Div {
        let t = *Theme::of(cx);
        let c = t.colors;
        let online = match self.health.get(&server.key) {
            Some(ServerHealth::Up { online, .. }) => *online,
            _ => None,
        };
        let online = online.map(|n| {
            let line = Text::new(Key::ServerOnline).arg("count", n.to_string());
            div().min_w_0().truncate().child(line.resolve())
        });
        let auto_key = server.key.clone();
        let auto = server.auto_login.then(|| {
            div()
                .debug_selector(move || format!("auto-login-{auto_key}"))
                .min_w_0()
                .truncate()
                .px(px(4.))
                .rounded(t.radius.sm)
                .bg(c.bg_active)
                .text_size(t.text.xxs)
                .child(Text::new(Key::ServersAutoLogin).resolve())
        });
        div()
            .overflow_hidden()
            .child(
                div()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(c.header_primary)
                    .child(Self::row_name(server, cx)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .text_size(t.text.xs)
                    .text_color(c.text_muted)
                    .children(online)
                    .children(auto),
            )
    }

    /// The dot and how long the server took, or what is wrong.
    fn ping_cell(&self, server: &SavedServer, cx: &App) -> Div {
        let c = Theme::of(cx).colors;
        let (mark, line, color) = self.row_health(server, cx);
        // A sign-in under way says so in place of the time.
        let launching = (self.models.read(cx).servers.read(cx)).is_launching(&server.key);
        let health = self.health.get(&server.key).filter(|_| !launching);
        let (ping, color) = match health {
            Some(ServerHealth::Up { latency, .. }) => (
                Some(
                    Text::new(Key::ServerLatency)
                        .arg("ms", latency.as_millis().to_string())
                        .resolve(),
                ),
                if *latency < SLOW_ANSWER {
                    c.text_positive
                } else {
                    color
                },
            ),
            _ => (line, color),
        };
        let took = health.and_then(|h| match h {
            ServerHealth::Up { latency, .. } => {
                Some(Text::new(Key::ServerLatencyIs).arg("ms", latency.as_millis().to_string()))
            }
            _ => None,
        });
        let key = server.key.clone();
        div()
            .flex_none()
            .w(px(PING))
            .flex()
            .items_center()
            .gap(px(6.))
            .children(mark.map(dot))
            .children(ping.map(|p| {
                let took = took.map(|t| tooltip(t.resolve()));
                div()
                    .id("health")
                    .debug_selector(move || format!("health-{key}"))
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(color)
                    .when_some(took, |d, t| d.tooltip(t))
                    .child(p)
            }))
    }

    fn table_row(&self, server: &SavedServer, all: bool, cx: &Context<Self>) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let active = self.selected.as_deref() == Some(server.key.as_str());
        let id = SharedString::from(format!("server-{}", server.key));
        let pick = cx.entity().downgrade();
        let [k1, last_key] = std::array::from_fn(|_| server.key.clone());
        let address = div()
            .truncate()
            .font_family(mono_font())
            .text_size(t.text.xs)
            .text_color(c.text_muted)
            .child(streamer::cover(UserText::new(server.address.clone()).0, cx));
        let last = self
            .last_time(server, cx)
            .unwrap_or_else(|| Text::new(Key::ServerNever).resolve());
        columns(div(), cx)
            .id(gpui::ElementId::Name(id.clone()))
            .map(|d| pressable(d, cx))
            .debug_selector(move || id.to_string())
            .min_h(px(46.))
            .py(px(4.))
            .text_size(t.text.sm)
            .cursor_pointer()
            .map(|d| {
                if active {
                    d.bg(c.bg_active)
                } else {
                    d.hover(move |s| s.bg(c.bg_hover))
                }
            })
            .on_click(move |_, window, cx| {
                pick.update(cx, |v, cx| v.click_server(&k1, window, cx))
                    .ok();
            })
            .child(
                ServerIcon::new(server.key.clone(), server.shown_name().to_owned(), px(ICON))
                    .radius(t.radius.sm),
            )
            .child(share(1.4).child(self.name_cell(server, cx)))
            .child(share(1.2).child(address))
            .child(self.ping_cell(server, cx))
            .when(all, |d| {
                d.child(
                    share(0.8)
                        .truncate()
                        .child(UserText::new(server.username.clone()).0),
                )
                .child(
                    share(1.)
                        .debug_selector(move || format!("last-{last_key}"))
                        .truncate()
                        .text_color(c.text_muted)
                        .child(last),
                )
            })
            .child(
                div()
                    .flex_none()
                    .w(px(MENU))
                    .flex()
                    .justify_end()
                    .child(self.row_menu(server, cx)),
            )
            .into_any_element()
    }

    /// What is known about the picked server.
    fn facts(&self, server: &SavedServer, cx: &Context<Self>) -> Div {
        let t = *Theme::of(cx);
        let c = t.colors;
        let health = self.health.get(&server.key);
        let on_off = |on| Text::new(if on { Key::DeckOn } else { Key::DeckOff }).resolve();
        let mut facts = vec![(Key::DeckStatus, status_text(health))];
        if let Some(ServerHealth::Up {
            online: Some(n), ..
        }) = health
        {
            let line = Text::new(Key::ServerOnline).arg("count", n.to_string());
            facts.push((Key::DeckOnline, line.resolve()));
        }
        facts.push((
            Key::DeckCompatibility,
            Text::new(compatibility(health)).resolve(),
        ));
        let remembered = server.remembered.is_some() && !server.session_only;
        facts.push((Key::RememberPassword, on_off(remembered)));
        facts.push((Key::AutoConnect, on_off(server.auto_login)));
        let mark = self.row_health(server, cx).0;
        let pairs = facts.into_iter().map(move |(name, value)| {
            div()
                .w_1_2()
                .flex()
                .items_center()
                .gap(px(8.))
                .py(px(4.))
                .child(caption(name, cx).w(px(130.)).flex_none())
                .children(mark.filter(|_| name == Key::DeckStatus).map(dot))
                .child(div().min_w_0().child(value))
        });
        let title = naming(Key::DeckInfo, server, cx).resolve().to_uppercase();
        div()
            .debug_selector(|| "server-info".into())
            .m(px(12.))
            .rounded(t.radius.sm)
            .border_1()
            .border_color(c.border)
            .bg(c.bg_tertiary)
            .child(
                div()
                    .min_h(px(34.))
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .border_b_1()
                    .border_color(c.border)
                    .text_size(t.text.xxs)
                    .font_weight(FontWeight::BOLD)
                    .text_color(c.text_muted)
                    .child(title),
            )
            .child(
                div()
                    .px(px(12.))
                    .py(px(6.))
                    .flex()
                    .flex_wrap()
                    .text_size(t.text.sm)
                    .children(pairs),
            )
    }

    /// The bar along the bottom: how many servers answer and the last one
    /// used.
    pub(super) fn status_bar(&self, cx: &Context<Self>) -> Div {
        let t = *Theme::of(cx);
        let c = t.colors;
        let known: Vec<bool> = (self.servers.iter())
            .filter_map(|s| answered(self.health.get(&s.key)))
            .collect();
        let count = Text::new(Key::DeckReachableCount)
            .arg(
                "reachable",
                known.iter().filter(|a| **a).count().to_string(),
            )
            .arg("total", known.len().to_string())
            .resolve();
        let last = (self.servers.iter())
            .filter(|s| s.last_connected.is_some())
            .max_by_key(|s| s.last_connected)
            .and_then(|s| self.last_time(s, cx).map(|when| (s, when)))
            .map(|(s, when)| {
                naming(Key::DeckLast, s, cx)
                    .arg("when", when.to_string())
                    .resolve()
            });
        div()
            .flex_none()
            .min_h(px(30.))
            .px(px(12.))
            .flex()
            .items_center()
            .gap(px(16.))
            .border_t_1()
            .border_color(c.border)
            .text_size(t.text.xs)
            .text_color(c.text_muted)
            .child(count)
            .children(last)
    }
}

#[cfg(test)]
mod tests {
    use gpui::TestAppContext;

    use super::*;

    /// A host without a dot is an address too.
    #[gpui::test]
    fn a_sentence_covers_an_address_while_streaming(cx: &mut TestAppContext) {
        let server = SavedServer {
            key: "nas:8443".into(),
            address: "nas:8443".into(),
            name: String::new(),
            username: String::new(),
            last_connected: None,
            accounts: Vec::new(),
            remembered: None,
            session_only: false,
            auto_login: false,
            external_content: None,
            own_name: String::new(),
            icon: None,
            epoch: None,
        };
        owncord_ui::testing::init(cx);
        let said =
            |cx: &mut TestAppContext| cx.update(|cx| naming(Key::DeckInfo, &server, cx).resolve());
        assert!(said(cx).contains("nas"));
        cx.update(|cx| streamer::set(true, cx));
        assert!(!said(cx).contains("nas"), "{}", said(cx));
    }
}
