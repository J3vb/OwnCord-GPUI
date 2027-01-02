//! The listed servers as cards, and the lines that stand for them (J3vb/OwnCord
//! `Client/src/features/discovery/DiscoverList.ts`, AGPL-3.0).

use gpui::{
    AnyElement, App, Context, Div, ElementId, FontWeight, InteractiveElement as _,
    IntoElement as _, ParentElement as _, SharedString, Stateful, StatefulInteractiveElement as _,
    Styled as _, div, prelude::FluentBuilder as _, px, relative,
};
use owncord_client::server_list::{DIRECTORY_URL, ListedServer};
use owncord_ui::scroll_bar::{Bar, barred_list};
use owncord_ui::with_stops;
use owncord_ui::{
    Button, ButtonKind, Key, Text, Theme, UserText, language_name, listed_tile, pressable,
    region_text, tag_text,
};

use super::{ConnectView, LINE};

/// What a card goes by.
fn card_id(key: &str) -> ElementId {
    SharedString::from(format!("listed-{key}")).into()
}

/// A link of the list, which opens in the browser.
pub(super) fn web_link(id: &'static str, key: Key, url: String, cx: &App) -> Stateful<Div> {
    let t = Theme::of(cx);
    pressable(div().id(id), cx)
        .debug_selector(move || id.into())
        .rounded(t.radius.sm)
        .cursor_pointer()
        .text_size(t.text.xs)
        .text_color(t.colors.text_link)
        .hover(|s| s.underline())
        .on_click(move |_, _, cx| cx.open_url(&url))
        .child(Text::new(key).resolve())
}

/// The tags of `server`, and its languages and region behind them.
fn meta(server: &ListedServer, cx: &App) -> Div {
    let t = Theme::of(cx);
    let c = t.colors;
    let tags = server.tags.iter().map(|tag| {
        div()
            .px(px(7.))
            .py(px(1.))
            .border_1()
            .border_color(c.border)
            .rounded(t.radius.sm)
            .text_color(c.text_normal)
            .child(tag_text(*tag).resolve())
    });
    let languages = server.languages.iter().map(|code| language_name(code));
    let region = server.region.map(|region| region_text(region).resolve());
    let spoken: Vec<SharedString> = languages.chain(region).collect();
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(6.))
        .text_size(t.text.xs)
        .text_color(c.text_muted)
        .children(tags)
        .when(!spoken.is_empty(), |d| {
            d.child(div().child(spoken.join(" \u{B7} ")))
        })
}

impl ConnectView {
    /// One server of the list, without what a click does.
    fn card(&self, server: &ListedServer, cx: &App) -> Stateful<Div> {
        let t = *Theme::of(cx);
        let c = t.colors;
        let id = card_id(server.key.as_str());
        let name = format!("listed-{}", server.key.as_str());
        let picked = self.browse.picked.as_deref() == Some(server.key.as_str());
        let (sign_up, color) = if server.needs_approval {
            (Key::DiscoverApproval, c.text_warning)
        } else {
            (Key::DiscoverOpen, c.text_positive)
        };
        let top = div()
            .flex()
            .items_baseline()
            .gap(px(10.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(c.header_primary)
                    .child(UserText::new(server.name.clone()).0),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(t.text.xs)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(color)
                    .child(Text::new(sign_up).resolve()),
            );
        let about = div()
            .text_size(t.text.sm)
            .line_height(relative(1.4))
            .child(UserText::new(server.description.clone()).0);
        with_stops(false, || pressable(div().id(id), cx))
            .debug_selector(move || name)
            .relative()
            .w_full()
            .p(px(12.))
            .flex()
            .items_start()
            .gap(px(12.))
            .border_b_1()
            .border_color(c.border)
            .text_size(t.text.md)
            .line_height(relative(LINE))
            .cursor_pointer()
            .map(|d| match picked {
                true => {
                    let bar = div().absolute().left_0().top_0().bottom_0();
                    d.bg(c.bg_active).child(bar.w(px(3.)).bg(c.accent))
                }
                false => d.hover(move |s| s.bg(c.bg_hover)),
            })
            .child(listed_tile(&server.name, px(40.), t.text.lg, cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(5.))
                    .child(top)
                    .child(about)
                    .child(meta(server, cx)),
            )
    }

    /// The words in place of the cards, and whether to offer another try.
    fn no_cards(&self) -> Option<(Key, bool)> {
        let browse = &self.browse;
        let listed = browse.servers.as_deref().map(<[_]>::len);
        match listed {
            _ if browse.failed => Some((Key::DiscoverFailed, true)),
            None => Some((Key::DiscoverLoading, false)),
            Some(0) => Some((Key::DiscoverEmpty, false)),
            Some(_) if browse.shown.is_empty() => Some((Key::DiscoverNoMatch, false)),
            Some(_) => None,
        }
    }

    fn said(&self, key: Key, retry: bool, cx: &Context<Self>) -> Div {
        let t = Theme::of(cx);
        let retry = retry.then(|| {
            let me = cx.entity().downgrade();
            let button = Button::new(
                "discover-retry",
                ButtonKind::Secondary,
                Text::new(Key::DiscoverRetry),
            );
            div()
                .debug_selector(|| "discover-retry".into())
                .child(button.on_click(move |_, cx| {
                    me.update(cx, |v, cx| v.load_listed(cx)).ok();
                }))
        });
        div()
            .debug_selector(|| "discover-said".into())
            .px(px(12.))
            .py(px(20.))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(20.))
            .text_size(t.text.sm)
            .text_color(t.colors.text_muted)
            .child(div().text_center().child(Text::new(key).resolve()))
            .children(retry)
    }

    /// The cards of the wide screen, each built while it is in view.
    pub(super) fn card_list(&self, cx: &Context<Self>) -> AnyElement {
        let browse = &self.browse;
        let area = div().id("discover-list").relative().flex_1().min_h_0();
        if let Some((key, retry)) = self.no_cards() {
            return area.child(self.said(key, retry, cx)).into_any_element();
        }
        let keys: Vec<String> = browse.shown().map(|s| s.key.as_str().to_owned()).collect();
        browse.cards.begin_in(browse.rows.list());
        for (ix, key) in keys.iter().enumerate() {
            browse.cards.row_in(ix, card_id(key), cx);
        }
        (browse.cards).end(browse.picked.as_deref().map(card_id).as_ref());
        browse.rows.sync_focusable(keys, cx);
        let me = cx.weak_entity();
        let rows = browse.rows.element(move |ix, _, cx| {
            let card = me.upgrade().and_then(|view| {
                let v = view.read(cx);
                let server = v.browse.shown().nth(ix)?;
                let key = server.key.as_str().to_owned();
                let handle = v.browse.cards.drawn_row(ix, card_id(&key), cx);
                let card = handle.on(v.card(server, cx), cx);
                let me = me.clone();
                Some(card.on_click(move |_, _, cx| {
                    me.update(cx, |v, cx| v.pick_listed(&key, cx)).ok();
                }))
            });
            div().w_full().children(card).into_any_element()
        });
        self.card_keys(area, cx)
            .child(barred_list(rows, &browse.rows.list(), Bar::List))
            .child(browse.cards.entry())
            .into_any_element()
    }

    /// The cards of the narrow page, which scrolls them itself.
    pub(in crate::view) fn card_column(&self, cx: &Context<Self>) -> Stateful<Div> {
        let area = div().id("discover-list");
        if let Some((key, retry)) = self.no_cards() {
            return area.child(self.said(key, retry, cx));
        }
        let focus = &self.browse.cards;
        focus.begin();
        let cards: Vec<_> = self
            .browse
            .shown()
            .map(|server| {
                let key = server.key.as_str().to_owned();
                let handle = focus.row(card_id(&key), cx);
                let card = handle.on(self.card(server, cx), cx);
                let part = self.reveal.part(format!("listed-{key}"), div(), cx);
                part.child(card.on_click(cx.listener(move |v, _, _, cx| v.pick_listed(&key, cx))))
            })
            .collect();
        focus.end(self.browse.picked.as_deref().map(card_id).as_ref());
        self.card_keys(area, cx).children(cards)
    }

    fn card_keys(&self, area: Stateful<Div>, cx: &Context<Self>) -> Stateful<Div> {
        area.on_key_down(cx.listener(|v, ev, window, cx| {
            if v.browse.cards.on_key(ev, window, cx) {
                cx.stop_propagation();
            }
        }))
    }

    /// How many servers are shown, and who runs them.
    pub(in crate::view) fn listed_foot(&self, cx: &Context<Self>) -> Div {
        let browse = &self.browse;
        if browse.servers.is_none() || browse.failed {
            return div();
        }
        let t = Theme::of(cx);
        let c = t.colors;
        let count = browse.shown.len();
        let key = if count == 1 {
            Key::DiscoverCountOne
        } else {
            Key::DiscoverCount
        };
        let count = Text::new(key).arg("count", count.to_string());
        let yours = web_link(
            "discover-yours",
            Key::DiscoverYours,
            DIRECTORY_URL.to_owned(),
            cx,
        );
        div()
            .debug_selector(|| "discover-foot".into())
            .px(px(12.))
            .py(px(10.))
            .border_t_1()
            .border_color(c.border)
            .flex()
            .flex_wrap()
            .gap_x(px(4.))
            .text_size(t.text.xs)
            .line_height(relative(1.6))
            .text_color(c.text_muted)
            .child(count.resolve())
            .child(Text::new(Key::DiscoverNote).resolve())
            .child(yours)
    }
}
