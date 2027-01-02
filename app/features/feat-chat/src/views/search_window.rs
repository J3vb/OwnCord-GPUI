//! The search window: a box under the search button or the header's box,
//! with the words, what to search and the results. It searches as the words
//! are typed, stays open while hits are opened, and closes with Escape or a
//! click beside it.
//!
//! The box follows the current client's
//! `features/navigation/SearchOverlay.ts`, `searchDeckHead.ts` and
//! `styles/app/deck-search.css` (J3vb/OwnCord, AGPL-3.0).

use gpui::{
    AnyElement, App, Context, InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton,
    ParentElement as _, Pixels, StatefulInteractiveElement as _, Styled as _, Window, anchored,
    deferred, div, point, prelude::FluentBuilder as _, px,
};
use owncord_client::types::{SearchFailure, SearchSort};
use owncord_ui::chrome::TopBarControl as _;
use owncord_ui::components::{Segments, eyebrow};
use owncord_ui::kit::{Button, ButtonKind, IconName, icon, tooltip};
use owncord_ui::scroll_bar::{Bar, WithBar as _};
use owncord_ui::{Key, Text, Theme};
use owncord_viewmodel::{MIN_QUERY_CHARS, SearchStatus, is_searchable};

use super::search_rows::{HitList, hit_list};
use super::search_run::{Anchor, SearchWindow};
use super::shell::ServerShell;

/// The box is at least this wide, window allowing; the space kept to the
/// window's edges and under what it hangs from.
const MIN_W: f32 = 640.;
const EDGE: f32 = 8.;
const GAP: f32 = 10.;
/// The filters offered; a click adds one to the words.
const FILTERS: [&str; 4] = ["from:", "in:", "has:", "before:"];

impl ServerShell {
    /// Adds `filter` to the words, for its value to be typed.
    fn add_search_filter(&mut self, filter: &str, window: &mut Window, cx: &mut Context<Self>) {
        let typed = self.search.value(cx);
        let words = format!("{} {filter}", typed.trim());
        self.search.set_value(words.trim().to_owned(), window, cx);
        self.search.focus(window, cx);
        self.refresh_search_suggest(window, cx);
        cx.notify();
    }

    /// Up, Down and Escape in the window.
    fn search_window_key(
        &mut self,
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let k = &ev.keystroke;
        if k.modifiers.modified() {
            return;
        }
        match k.key.as_str() {
            "down" => self.step_pick(1, cx),
            "up" => self.step_pick(-1, cx),
            "escape" => self.close_search(window, cx),
            _ => return,
        }
        cx.stop_propagation();
    }
}

/// A line in place of results.
fn line(selector: &'static str, text: Text, cx: &App) -> AnyElement {
    let t = *Theme::of(cx);
    div()
        .debug_selector(move || selector.into())
        .flex_none()
        .px(px(20.))
        .py(px(12.))
        .text_size(t.text.md)
        .text_color(t.colors.text_muted)
        .child(text.resolve())
        .into_any_element()
}

/// "Search failed" with the button that asks again.
pub(super) fn failed(selector: &'static str, cx: &mut Context<ServerShell>) -> AnyElement {
    let me = cx.entity().downgrade();
    let retry = Button::new(
        "search-retry",
        ButtonKind::Secondary,
        Text::new(Key::SearchRetry),
    )
    .on_click(move |_, cx| {
        me.update(cx, |shell, cx| shell.retry_search(cx)).ok();
    });
    div()
        .flex_none()
        .flex()
        .flex_col()
        .items_start()
        .child(line(selector, Text::new(Key::SearchFailed), cx))
        .child(
            div()
                .debug_selector(|| "search-retry".into())
                .px(px(20.))
                .pb(px(8.))
                .child(retry),
        )
        .into_any_element()
}

/// What stands under the head: a line about the search, or the hits. The
/// window is at most `room` high.
fn results(
    shell: &ServerShell,
    open: &SearchWindow,
    room: Pixels,
    window: &Window,
    cx: &mut Context<ServerShell>,
) -> HitList {
    let words = shell.search.value(cx).trim().to_owned();
    if words.is_empty() {
        return HitList::All(Vec::new());
    }
    if !is_searchable(&words) {
        let least = Text::new(Key::SearchTooShort).arg("count", MIN_QUERY_CHARS.to_string());
        return HitList::All(vec![line("search-too-short", least, cx)]);
    }
    HitList::All(match open.results.status() {
        SearchStatus::Idle => Vec::new(),
        SearchStatus::Loading => {
            let text = Text::new(Key::SearchSearching);
            vec![line("search-searching", text, cx)]
        }
        SearchStatus::Failed(SearchFailure::BadQuery) => {
            let text = Text::new(Key::SearchBadFilter);
            vec![line("search-bad-filter", text, cx)]
        }
        SearchStatus::Failed(_) => vec![failed("search-failed", cx)],
        _ if open.results.hits().is_empty() => {
            vec![line("search-none", Text::new(Key::SearchNone), cx)]
        }
        _ => return hit_list(shell, open, room, window, cx),
    })
}

/// The channel or DM the search can be limited to, as its block reads.
fn scope_label(shell: &ServerShell, open: &SearchWindow, cx: &App) -> Option<Text> {
    let id = open.channel?;
    let models = shell.models.read(cx);
    let tree = models.shown_tree().read(cx);
    // DMs are not in the channel tree, and take no "#".
    if let Some(channel) = tree.channel(id) {
        let name = channel.name.to_string();
        return Some(Text::new(Key::SearchScopeChannel).arg("channel", name));
    }
    let title = super::dm_data::dm_title(models, open.session, id, cx)?;
    Some(Text::new(Key::SearchScopeDm).arg("name", title))
}

/// What to search, the filters and the order.
fn head(shell: &ServerShell, open: &SearchWindow, cx: &mut Context<ServerShell>) -> AnyElement {
    let t = *Theme::of(cx);
    let c = t.colors;
    let label = scope_label(shell, open, cx);
    let channel = label.as_ref().and(open.channel);
    let chosen = usize::from(channel.is_some() && open.scope.is_none());
    let me = cx.entity().downgrade();
    let mut scope = Segments::new("search-scope", chosen);
    if let Some(label) = label {
        scope = scope.segment("channel", label.resolve());
    }
    let scope = scope
        .segment("server", Text::new(Key::SearchScopeServer).resolve())
        .on_pick(move |i, _, cx| {
            let to = channel.filter(|_| i == 0);
            me.update(cx, |s, cx| s.set_search_scope(to, cx)).ok();
        });
    let me = cx.entity().downgrade();
    let sort = Segments::new(
        "search-sort",
        usize::from(open.sort == SearchSort::Relevance),
    )
    .segment("newest", Text::new(Key::SearchSortNewest).resolve())
    .segment("best", Text::new(Key::SearchSortBest).resolve())
    .on_pick(move |i, _, cx| {
        let to = [SearchSort::Recent, SearchSort::Relevance][i.min(1)];
        me.update(cx, |s, cx| s.set_search_sort(to, cx)).ok();
    });
    let filters = FILTERS.map(|filter| {
        owncord_ui::pressable(div().id(filter), cx)
            .debug_selector(move || format!("search-add-{filter}"))
            .h(px(26.))
            .px(px(8.))
            .flex()
            .items_center()
            .rounded(t.radius.sm)
            .border_1()
            .border_color(c.border_control)
            .bg(c.bg_primary)
            .text_size(t.text.sm)
            .text_color(c.text_muted)
            .cursor_pointer()
            .hover(move |s| s.bg(c.bg_hover))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.add_search_filter(filter, window, cx);
            }))
            .child(filter)
    });
    div()
        .flex_none()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(6.))
        .px(px(10.))
        .py(px(8.))
        .border_t_1()
        .border_color(c.border)
        .bg(c.bg_secondary)
        .child(eyebrow(&Text::new(Key::SearchScopeHeading).resolve(), &t))
        .child(scope)
        .child(eyebrow(&Text::new(Key::SearchFilterHeading).resolve(), &t))
        .children(filters)
        .child(div().ml_auto().child(sort))
        .into_any_element()
}

/// Where the box stands: centred under `under`, inside the window.
fn place(under: gpui::Bounds<Pixels>, window: &Window) -> (Pixels, Pixels, Pixels, Pixels) {
    let room = window.viewport_size();
    let edge = px(EDGE);
    let width = under.size.width.max(px(MIN_W)).min(room.width - edge * 2.);
    let centre = under.origin.x + under.size.width / 2.;
    let left = (centre - width / 2.).min(room.width - width - edge);
    let top = under.bottom() + px(GAP);
    let under_it = window.insets().effective().bottom + edge;
    let height = (room.height - top - under_it).max(px(0.));
    (left.max(edge), top, width, height)
}

/// The search button of the top bar, drawn as a field. A small window has
/// room for its icon only.
pub(super) fn search_button(
    shell: &ServerShell,
    window: &Window,
    cx: &mut Context<ServerShell>,
) -> impl IntoElement + use<> {
    let t = *Theme::of(cx);
    let c = t.colors;
    let folded = super::chrome::small(window);
    let label = Text::new(Key::SearchLabel).resolve();
    owncord_ui::pressable(div().id("search"), cx)
        .debug_selector(|| "search".into())
        .top_bar_control()
        .relative()
        .map(|d| {
            if folded {
                d.tooltip(tooltip(label.clone()))
                    .w(t.layout.row(px(28.)))
                    .flex_none()
                    .justify_center()
            } else {
                d.w(px(420.)).flex_shrink(1.).min_w(px(160.))
            }
        })
        .h(t.layout.row(px(28.)))
        .px(px(6.))
        .flex()
        .items_center()
        .gap(px(6.))
        .rounded(t.radius.sm)
        .bg(c.bg_input)
        .border_1()
        .border_color(c.border_control)
        .text_size(t.text.xs)
        .text_color(c.text_muted)
        .cursor_pointer()
        .on_click(cx.listener(|this, _, window, cx| this.open_search(Anchor::Top, window, cx)))
        .child(super::probes::probe(shell.search_top.clone()))
        .child(icon(IconName::Search).size(px(14.)).flex_none())
        .when(!folded, |d| {
            d.child(div().min_w_0().truncate().child(label))
        })
}

/// The results under a line, `None` without any.
fn results_box(results: HitList, open: &SearchWindow, cx: &App) -> Option<AnyElement> {
    let around = div()
        .id("search-results")
        .debug_selector(|| "search-results".into())
        .min_h_0()
        .border_t_1()
        .border_color(Theme::of(cx).colors.border);
    match results {
        HitList::All(lines) if lines.is_empty() => None,
        HitList::All(lines) => Some(
            around
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .children(lines)
                .with_bar_of(&open.scroll, Bar::List)
                .into_any_element(),
        ),
        HitList::InView(list) => Some(around.flex_1().child(list).into_any_element()),
    }
}

/// The window over the shell, `None` while it is closed.
pub(super) fn search_window(
    shell: &ServerShell,
    window: &mut Window,
    cx: &mut Context<ServerShell>,
) -> Option<AnyElement> {
    let open = shell.search_window.as_ref()?;
    let t = *Theme::of(cx);
    let c = t.colors;
    let under = match open.anchor {
        Anchor::Top => shell.search_top.get(),
        Anchor::Header => shell.search_header.get(),
    };
    let (left, top, width, height) = place(under, window);
    let input = div()
        .flex_none()
        .px(px(12.))
        .py(px(10.))
        .text_size(t.text.md)
        .child(shell.search.render_plain("search-input".into()));
    let suggestions = super::search_suggest::filter_list(shell, cx);
    let head = head(shell, open, cx);
    let results = results(shell, open, height, window, cx);
    let filled = matches!(results, HitList::InView(..));
    let panel = div()
        .id("search-window")
        .debug_selector(|| "search-window".into())
        .track_focus(&open.focus)
        .w(width)
        .max_h(height)
        .when(filled, |d| d.h(height))
        .flex()
        .flex_col()
        .overflow_hidden()
        .rounded(t.radius.sm)
        .border_1()
        .border_color(c.border_strong)
        .bg(c.bg_primary)
        .shadow_lg()
        // A press on the box is not one beside it.
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .capture_key_down(cx.listener(ServerShell::search_window_key))
        .child(input)
        .child(head)
        .children(suggestions)
        .children(results_box(results, open, cx));
    let scrim = div()
        .debug_selector(|| "search-scrim".into())
        .absolute()
        .inset_0()
        .occlude()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, window, cx| {
                // In the top bar a press that goes on moves the window.
                cx.stop_propagation();
                this.close_search(window, cx);
            }),
        )
        .child(anchored().position(point(left, top)).child(panel))
        .child(owncord_ui::toast::under_dialog());
    Some(deferred(scrim).into_any_element())
}
