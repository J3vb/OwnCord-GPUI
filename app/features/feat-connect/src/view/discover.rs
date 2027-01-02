//! The Discover tab beside the saved servers: the public server list, with
//! what the picked server says about itself in place of the form (UI-260).
//! It follows J3vb/OwnCord (AGPL-3.0) `Client/src/app/discoverBrowse.ts`,
//! `Client/src/app/discoverTab.ts` and `Client/src/styles/app/discover.css`.
//!
//! The list is downloaded once the tab opens, and only the server that the
//! user picks is asked anything.

use std::collections::HashMap;
use std::sync::Arc;

use gpui::{
    AnyElement, App, Context, Div, ElementId, FontWeight, InteractiveElement as _,
    IntoElement as _, ParentElement as _, StatefulInteractiveElement as _, Styled as _,
    Subscription, Task, Window, div, prelude::FluentBuilder as _, px,
};
use owncord_client::ServerHealth;
use owncord_client::server_list::{ListFilter, ListedServer};
use owncord_ui::tabs::TabLook;
use owncord_ui::{FieldEvent, Key, Text, TextField, Theme, VirtualRows};
use owncord_ui::{RowFocus, with_stops};

use super::ConnectView;
use crate::flow::Stage;
use crate::servers::add_error_text;

mod cards;
mod details;
mod filters;

/// The tabs, by the name that a click and the arrow keys know them by.
const MINE: &str = "servers-mine";
const DISCOVER: &str = "servers-discover";
/// How high a line of the cards and the details is, in heights of its words.
const LINE: f32 = 1.21;

/// `head`, which holds the tabs, with the line under them. It lies below the
/// tabs: the line of the chosen one covers it, where a border would be over
/// that one.
pub(super) fn under_tabs(head: Div, cx: &App) -> Div {
    let line = div().absolute().left_0().right_0().bottom_0().h(px(1.));
    (head.relative()).child(line.bg(Theme::of(cx).colors.border))
}

/// What came of asking the picked server how it is.
#[derive(Default)]
struct Look {
    /// The last answer; a new look leaves it until it has its own.
    health: Option<ServerHealth>,
    task: Option<Task<()>>,
}

/// The state of the Discover tab. It stays while the other tab is shown.
pub(super) struct Browse {
    open: bool,
    search: TextField,
    filter: ListFilter,
    /// The list as it came, `None` until it did.
    servers: Option<Arc<[ListedServer]>>,
    /// Those of it that pass the filter.
    shown: Vec<usize>,
    failed: bool,
    /// The download under way; only one runs.
    loading: Option<Task<()>>,
    /// The key of the picked server.
    picked: Option<String>,
    looks: HashMap<String, Look>,
    rows: VirtualRows<String>,
    cards: RowFocus,
    tabs: RowFocus,
}

impl Browse {
    pub(super) fn new(
        subs: &mut Vec<Subscription>,
        window: &mut Window,
        cx: &mut Context<ConnectView>,
    ) -> Self {
        let search = TextField::new(Text::new(Key::DiscoverSearch), false, window, cx);
        subs.push(search.subscribe(window, cx, |this, ev, _, cx| {
            if matches!(ev, FieldEvent::Changed) {
                let text = this.browse.search.value(cx).to_string();
                this.filter_by(|f| f.text = text, cx);
            }
        }));
        Self {
            open: false,
            search,
            filter: ListFilter::default(),
            servers: None,
            shown: Vec::new(),
            failed: false,
            loading: None,
            picked: None,
            looks: HashMap::new(),
            rows: VirtualRows::new(),
            cards: RowFocus::default(),
            tabs: RowFocus::across(),
        }
    }

    /// Shows the saved servers again.
    pub(super) fn close(&mut self) {
        self.open = false;
    }

    /// The servers that pass the filter.
    fn shown(&self) -> impl Iterator<Item = &ListedServer> {
        let servers = self.servers.as_deref().unwrap_or_default();
        self.shown.iter().filter_map(|ix| servers.get(*ix))
    }

    fn picked(&self) -> Option<&ListedServer> {
        let picked = self.picked.as_deref()?;
        self.shown().find(|s| s.key.as_str() == picked)
    }

    /// Applies the filter anew. A picked server that it hides is let go.
    fn narrow(&mut self) {
        let servers = self.servers.as_deref().unwrap_or_default();
        self.shown = (servers.iter().enumerate())
            .filter(|(_, server)| self.filter.matches(server))
            .map(|(ix, _)| ix)
            .collect();
        if self.picked().is_none() {
            self.picked = None;
        }
    }

    /// The download is over.
    fn loaded(&mut self, servers: Option<Arc<[ListedServer]>>) {
        self.loading = None;
        self.failed = servers.is_none();
        if servers.is_some() {
            self.servers = servers;
            self.drop_gone_filters();
            self.narrow();
        }
    }
}

impl ConnectView {
    /// Whether the public servers are shown: a sign-in that runs, a code
    /// that is asked for and a phone's code go before them.
    pub fn browsing(&self) -> bool {
        self.browse.open && self.can_browse() && self.backend.discovery().is_some()
    }

    fn can_browse(&self) -> bool {
        self.flow.stage() == &Stage::Form && self.qr.is_none()
    }

    /// The Discover tab, or the one with the saved servers.
    pub fn show_discover(&mut self, open: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.in_use(cx);
        self.browse.open = open;
        if open {
            self.list_open = false;
            self.load_listed(cx);
        } else {
            self.field_left(window, cx);
        }
        cx.notify();
    }

    /// The settings closed, which can turn the list off or on.
    pub(super) fn follow_discovery_setting(&mut self, cx: &mut Context<Self>) {
        if self.backend.discovery().is_none() {
            self.browse.close();
        }
        cx.notify();
    }

    /// Asks for the list; a download that runs goes on.
    fn load_listed(&mut self, cx: &mut Context<Self>) {
        let Some(discovery) = self.backend.discovery() else {
            return;
        };
        if self.browse.loading.is_some() {
            return;
        }
        self.browse.failed = false;
        let list = discovery.load(cx);
        self.browse.loading = Some(cx.spawn(async move |this, cx| {
            let servers = list.await;
            this.update(cx, |v, cx| {
                v.browse.loaded(servers);
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    fn filter_by(&mut self, change: impl FnOnce(&mut ListFilter), cx: &mut Context<Self>) {
        change(&mut self.browse.filter);
        self.browse.narrow();
        cx.notify();
    }

    /// A click on a listed server: what it says about itself shows, and it is
    /// asked how it is.
    fn pick_listed(&mut self, key: &str, cx: &mut Context<Self>) {
        self.browse.picked = Some(key.to_owned());
        self.reveal.ask();
        self.look_at_picked(cx);
        cx.notify();
    }

    /// Nobody is asked about a certificate here: one that is not trusted yet
    /// still says that the server answers.
    fn look_at_picked(&mut self, cx: &mut Context<Self>) {
        let Some(server) = self.browse.picked() else {
            return;
        };
        let (key, host) = (server.key.as_str().to_owned(), server.host.clone());
        let look = self.browse.looks.entry(key.clone()).or_default();
        if look.task.is_some() {
            return;
        }
        let health = self.backend.check_health(&host, cx);
        look.task = Some(cx.spawn(async move |this, cx| {
            let health = health.await;
            this.update(cx, |v, cx| {
                if let Some(look) = v.browse.looks.get_mut(&key) {
                    *look = Look {
                        health: Some(health),
                        task: None,
                    };
                }
                cx.notify();
            })
            .ok();
        }));
    }

    /// The button under the picked server: one that is saved already is
    /// signed in to, another one is saved and asked for an account.
    fn join_picked(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(server), Some(discovery)) =
            (self.browse.picked().cloned(), self.backend.discovery())
        else {
            return;
        };
        discovery.join(&server);
        let key = server.key.as_str();
        self.browse.close();
        self.servers = self.backend.saved_servers();
        if let Some(address) = self.saved_address(key) {
            self.click_server(key, window, cx);
            self.check_one(key.to_owned(), address, cx);
        } else if let Err(why) = self.add_server(server.name_to_save(), &server.host, window, cx) {
            // The list of saved servers is full: the address is not lost, and
            // what was typed for another server is not for this one.
            self.sign_in_instead(&server.host.into(), &"".into(), window, cx);
            self.username.focus(window, cx);
            self.flow.show_error(add_error_text(why));
        } else {
            self.show_register(&server.host, "", window, cx);
        }
        cx.notify();
    }

    fn saved_address(&self, key: &str) -> Option<String> {
        let saved = self.servers.iter().find(|s| s.key == key);
        saved.map(|s| s.address.clone())
    }

    /// The two tabs, while the user wants the public list at all.
    pub(super) fn server_tabs(&self, cx: &Context<Self>) -> Option<Div> {
        self.backend.discovery()?;
        let off = !self.can_browse();
        let on = self.browse.open && !off;
        let tabs = &self.browse.tabs;
        tabs.begin();
        let tab = |id: &'static str, key: Key, chosen: bool| {
            let tab = with_stops(false, || {
                TabLook::SignIn.tab(id, Text::new(key), chosen, cx)
            });
            if off {
                return tab;
            }
            let tab = tabs.row(id, cx).on(tab, cx);
            tab.on_click(cx.listener(move |v, _, window, cx| {
                v.browse.tabs.focus(&id.into(), window, cx);
                v.show_discover(id == DISCOVER, window, cx);
            }))
        };
        let strip = TabLook::SignIn
            .strip(cx)
            .self_stretch()
            .ml(px(-8.))
            .when(off, |d| d.opacity(0.5))
            .child(tab(MINE, Key::DiscoverMine, !on))
            .child(tab(DISCOVER, Key::DiscoverTab, on));
        tabs.end(Some(&ElementId::from(if on { DISCOVER } else { MINE })));
        // The arrow keys open the tab they go to.
        Some(strip.on_key_down(cx.listener(|v, ev, window, cx| {
            if v.browse.tabs.on_key(ev, window, cx) {
                let discover = v.browse.tabs.is_on(&DISCOVER.into(), window);
                v.show_discover(discover, window, cx);
                cx.stop_propagation();
            }
        })))
    }

    /// The tabs over the panel, or what the panel is.
    pub(super) fn panel_head(&self, cx: &Context<Self>) -> Div {
        let t = Theme::of(cx);
        let c = t.colors;
        let head = div().min_h(px(40.)).px(px(12.)).flex().items_center();
        if let Some(tabs) = self.server_tabs(cx) {
            return under_tabs(head, cx).child(tabs);
        }
        let head = head.border_b_1().border_color(c.border);
        head.text_size(t.text.xs)
            .font_weight(FontWeight::BOLD)
            .text_color(c.text_muted)
            .child(Text::new(Key::ServersHeading).resolve().to_uppercase())
    }

    /// The public list in the wide screen's panel, under the tabs.
    pub(super) fn listed_panel(&self, cx: &Context<Self>) -> [AnyElement; 3] {
        [
            self.filter_bar(cx).into_any_element(),
            self.card_list(cx),
            self.listed_foot(cx).into_any_element(),
        ]
    }
}
