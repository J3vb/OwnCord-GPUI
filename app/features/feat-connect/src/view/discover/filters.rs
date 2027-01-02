//! The search field and the three filters over the public list. They offer
//! only what some listed server has.

use gpui::{
    AnyElement, App, Context, Div, InteractiveElement as _, IntoElement as _, ParentElement as _,
    SharedString, Styled as _, WeakEntity, div, px,
};
use owncord_client::server_list::{ListFilter, ListedServer, Region, Tag};
use owncord_ui::{
    Button, ButtonKind, Key, MenuItem, Text, Theme, UserText, language_name, region_text, tag_text,
};

use super::{Browse, ConnectView};

/// How high the field and the filters are.
const HEIGHT: f32 = 34.;

/// The languages of `servers`, by their English names.
fn languages(servers: &[ListedServer]) -> Vec<(String, SharedString)> {
    let mut found: Vec<_> = (servers.iter().flat_map(|s| &s.languages))
        .map(|code| (code.clone(), language_name(code)))
        .collect();
    found.sort_by(|a, b| a.1.cmp(&b.1));
    found.dedup();
    found
}

fn tags(servers: &[ListedServer]) -> impl Iterator<Item = Tag> {
    let used = |tag: &Tag| servers.iter().any(|s| s.tags.contains(tag));
    (Tag::ALL.iter().copied()).filter(used)
}

fn regions(servers: &[ListedServer]) -> impl Iterator<Item = Region> {
    let used = |region: &Region| servers.iter().any(|s| s.region == Some(*region));
    (Region::ALL.iter().copied()).filter(used)
}

impl Browse {
    /// A new list may have no server left for what was chosen: its menu would
    /// not offer that any more.
    pub(super) fn drop_gone_filters(&mut self) {
        let servers = self.servers.as_deref().unwrap_or_default();
        let filter = &mut self.filter;
        filter.tag = filter.tag.filter(|tag| tags(servers).any(|t| t == *tag));
        filter.region = (filter.region).filter(|region| regions(servers).any(|r| r == *region));
        filter.language = (filter.language.take())
            .filter(|code| servers.iter().any(|s| s.languages.contains(code)));
    }
}

/// A filter's entries; the first one lets every server through.
struct Choices<T> {
    any: Key,
    offered: Vec<(T, SharedString)>,
    chosen: Option<T>,
    set: fn(&mut ListFilter, Option<T>),
}

impl<T: Clone + PartialEq + 'static> Choices<T> {
    fn button(self, id: &'static str, me: &WeakEntity<ConnectView>, cx: &App) -> AnyElement {
        let any = Text::new(self.any).resolve();
        let chosen = (self.offered.iter()).find(|(value, _)| Some(value) == self.chosen.as_ref());
        let label = chosen.map_or_else(|| any.clone(), |(_, name)| name.clone());
        let offered = self.offered.iter().cloned();
        let entries = offered.map(|(value, name)| (Some(value), name));
        let items = std::iter::once((None, any))
            .chain(entries)
            .map(|(value, name)| {
                let (me, set) = (me.clone(), self.set);
                let picked = value == self.chosen;
                let item = MenuItem::user(UserText(name), move |_, cx| {
                    let value = value.clone();
                    me.update(cx, |v, cx| v.filter_by(|f| set(f, value), cx))
                        .ok();
                });
                item.picked(picked)
            })
            .collect();
        let button = Button::user(id, ButtonKind::Secondary, UserText(label));
        div()
            .debug_selector(move || id.into())
            .max_w(px(160.))
            .child(button.as_field(HEIGHT, cx).caret().with_menu(items))
            .into_any_element()
    }
}

impl ConnectView {
    pub(in crate::view) fn filter_bar(&self, cx: &Context<Self>) -> Div {
        let browse = &self.browse;
        let servers = browse.servers.as_deref().unwrap_or_default();
        let filter = &browse.filter;
        let me = cx.entity().downgrade();
        let tag = Choices {
            any: Key::DiscoverAnyTag,
            offered: tags(servers).map(|t| (t, tag_text(t).resolve())).collect(),
            chosen: filter.tag,
            set: |f, tag| f.tag = tag,
        };
        let language = Choices {
            any: Key::DiscoverAnyLanguage,
            offered: languages(servers),
            chosen: filter.language.clone(),
            set: |f, language| f.language = language,
        };
        let region = Choices {
            any: Key::DiscoverAnyRegion,
            offered: (regions(servers).map(|r| (r, region_text(r).resolve()))).collect(),
            chosen: filter.region,
            set: |f, region| f.region = region,
        };
        div()
            .debug_selector(|| "discover-bar".into())
            .px(px(12.))
            .py(px(10.))
            .border_b_1()
            .border_color(Theme::of(cx).colors.border)
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .child(
                div()
                    .debug_selector(|| "discover-search".into())
                    .flex_grow(1.)
                    .flex_basis(px(180.))
                    .min_w_0()
                    .child(
                        browse
                            .search
                            .render_low("discover-search".into(), HEIGHT, cx),
                    ),
            )
            .child(tag.button("discover-tag", &me, cx))
            .child(language.button("discover-language", &me, cx))
            .child(region.button("discover-region", &me, cx))
    }
}
