//! The filter list under the message search field (`docs/design.md` UI-33):
//! what fits the filter being typed, then the filter words with a hint. Up
//! and Down move, Tab or a click completes, Enter searches the words as
//! they are.

use owncord_services::Spot;
use owncord_ui::dialog::popup;
use owncord_ui::scroll_bar::{Bar, WithBar as _};
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnchoredPositionMode, AnyElement, App, Context, FontWeight, InteractiveElement as _,
    IntoElement as _, ParentElement as _, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, anchored, deferred, div, point,
    prelude::FluentBuilder as _, px,
};
use owncord_client::types::ChannelRow;
use owncord_ui::Avatar;
use owncord_ui::fonts::MONO_FONT;
use owncord_ui::kit::icon;
use owncord_ui::{Key, Text, Theme, UserText};
use owncord_viewmodel::MIN_QUERY_CHARS;
use owncord_viewmodel::search_suggest::{
    CaretToken, FilterSuggestion, caret_token, filter_suggestions,
};

use super::autocomplete::kind_label;
use super::search_panel::SearchMode;
use super::shell::ServerShell;

/// The open list.
pub(crate) struct FilterList {
    /// The text before the caret the rows were made for.
    before: String,
    token: CaretToken,
    rows: Vec<FilterSuggestion>,
    pick: usize,
    scroll: ScrollHandle,
}

impl ServerShell {
    /// The picked row of the filter list (tests).
    pub fn filter_pick(&self) -> Option<usize> {
        self.search_suggest.as_ref().map(|l| l.pick)
    }

    /// The rows of the open filter list (tests): what the field's text
    /// before the caret becomes with each.
    pub fn filter_rows(&self) -> Option<Vec<String>> {
        let list = self.search_suggest.as_ref()?;
        Some(
            list.rows
                .iter()
                .map(|r| {
                    let (at, with) = r.completion(&list.before);
                    format!("{}{with}", list.before.get(..at).unwrap_or(""))
                })
                .collect(),
        )
    }

    /// Makes the list for the text before the caret; there is none while
    /// jumping, while the field holds the words the results are for, over a selection or during an input method's composition.
    pub(crate) fn refresh_search_suggest(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search_suggest = None;
        if self.search_mode != SearchMode::Messages {
            return;
        }
        // The words of the results shown need no completing.
        let text = self.search.value(cx);
        if self.shown_query() == Some(text.trim()) {
            return;
        }
        let Some(before) = self.search.text_before_caret(window, cx) else {
            return;
        };
        let m = self.models.read(cx);
        let members: Vec<_> = m
            .shown_members()
            .read(cx)
            .members()
            .iter()
            .map(|x| Arc::clone(&x.row))
            .collect();
        let channels: Vec<Arc<ChannelRow>> = m
            .shown_tree()
            .read(cx)
            .groups()
            .iter()
            .flat_map(|g| g.channels.iter().cloned())
            .collect();
        let rows = filter_suggestions(&before, &members, &channels);
        self.search_suggest = (!rows.is_empty()).then(|| FilterList {
            token: caret_token(&before),
            before,
            rows,
            pick: 0,
            scroll: ScrollHandle::new(),
        });
    }

    /// Up, Down and Tab while the list shows; `false` leaves the key alone.
    pub(crate) fn search_suggest_key(
        &mut self,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.search_mode != SearchMode::Messages || !self.search.is_focused(window, cx) {
            return false;
        }
        // An input method that is composing keeps its keys; the field reports
        // no change when it starts, so the list may still be there.
        if self.search.text_before_caret(window, cx).is_none() {
            return false;
        }
        let Some(list) = self.search_suggest.as_mut() else {
            return false;
        };
        let n = list.rows.len();
        match key {
            "down" => list.pick = (list.pick + 1) % n,
            "up" => list.pick = (list.pick + n - 1) % n,
            "tab" => {
                let pick = list.pick;
                self.complete_filter(pick, window, cx);
                return true;
            }
            _ => return false,
        }
        list.scroll.scroll_to_item(child_index(list, list.pick));
        cx.notify();
        true
    }

    /// Puts row `ix` into the field. The caret may have moved since the
    /// rows were made: then they are made again and nothing is typed.
    fn complete_filter(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let now = self.search.text_before_caret(window, cx);
        if let Some(list) = self.search_suggest.take()
            && let Some(row) = list.rows.get(ix)
            && now.as_ref() == Some(&list.before)
        {
            let (at, with) = row.completion(&list.before);
            self.search.replace_before_caret(at, &with, window, cx);
        }
        self.search.focus(window, cx);
        self.refresh_search_suggest(window, cx);
        cx.notify();
    }
}

/// The child index of row `pick`: the headings come before their rows.
fn child_index(list: &FilterList, pick: usize) -> usize {
    let mut at = pick + usize::from(first_heading(list).is_some());
    if list.rows.get(pick).is_some_and(FilterSuggestion::is_word) {
        at += 1;
    }
    at
}

/// The heading over the values, `None` when the filter has none to list.
fn first_heading(list: &FilterList) -> Option<SharedString> {
    let key = list.token.key?;
    let query = &list.token.query;
    let any = list.rows.first().is_some_and(|r| !r.is_word());
    let text = match key {
        "before" | "after" | "during" => Key::SuggestDate,
        _ if !any => return None,
        "in" if query.is_empty() => Key::SuggestChannels,
        "in" => Key::SuggestChannelsMatching,
        "from" | "mentions" if query.is_empty() => Key::SuggestMembers,
        "from" | "mentions" => Key::SuggestMembersMatching,
        _ => Key::SuggestValues,
    };
    Some(
        Text::new(text)
            .arg("key", key)
            .arg("query", query.clone())
            .resolve(),
    )
}

fn hint(word: &str) -> Key {
    match word {
        "from" | "mentions" => Key::SuggestHintMember,
        "in" => Key::SuggestHintChannel,
        "has" => Key::SuggestHintHas,
        "pinned" => Key::SuggestHintPinned,
        _ => Key::SuggestHintDate,
    }
}

fn heading(text: SharedString, divided: bool, cx: &App) -> AnyElement {
    let t = Theme::of(cx);
    div()
        .flex_none()
        .px(t.space.s3)
        .pt(t.space.s2)
        .pb(t.space.s1)
        .when(divided, |d| {
            d.mt(t.space.s1).border_t_1().border_color(t.colors.border)
        })
        .text_size(t.text.xs)
        .font_weight(FontWeight::BOLD)
        .text_color(t.colors.text_muted)
        .truncate()
        .child(UserText::new(text.to_uppercase()).0)
        .into_any_element()
}

/// The line under the rows: what the keys do, or why Enter did not search.
fn key_line(shell: &ServerShell, cx: &App) -> gpui::Div {
    let t = Theme::of(cx);
    let c = t.colors;
    let line = div().px(t.space.s3).text_size(t.text.xs);
    if shell.search_short {
        let least = Text::new(Key::SearchTooShort).arg("count", MIN_QUERY_CHARS.to_string());
        line.debug_selector(|| "search-too-short".into())
            .text_color(c.text_warning)
            .child(least.resolve())
    } else {
        line.text_color(c.text_muted)
            .child(Text::new(Key::SuggestKeys).resolve())
    }
}

/// The list under the field, `None` while there is none.
pub(crate) fn filter_list(
    shell: &ServerShell,
    cx: &mut Context<ServerShell>,
) -> Option<AnyElement> {
    let list = shell.search_suggest.as_ref()?;
    let names = Rc::clone(&shell.names.borrow());
    let t = *Theme::of(cx);
    let c = t.colors;
    let mut children: Vec<AnyElement> = Vec::new();
    let first = first_heading(list);
    let mut divided = first.is_some();
    children.extend(first.map(|h| heading(h, false, cx)));
    let mut words = false;
    for (ix, row) in list.rows.iter().enumerate() {
        if row.is_word() && !words {
            words = true;
            let text = Text::new(Key::SuggestAddFilter).resolve();
            children.push(heading(text, std::mem::take(&mut divided), cx));
        }
        let note = |text: SharedString| {
            div()
                .min_w_0()
                .truncate()
                .text_color(c.text_muted)
                .child(UserText::new(text).0)
        };
        let label = |text: String| {
            div()
                .min_w_0()
                .truncate()
                .text_color(c.text_normal)
                .child(UserText::new(text).0)
        };
        let d = div()
            .id(("filter-row", ix))
            .debug_selector(move || format!("filter-row-{ix}"))
            .flex_none()
            .h(px(34.))
            .px(t.space.s3)
            .flex()
            .items_center()
            .gap(t.space.s2)
            .rounded(t.radius.sm)
            .cursor_pointer()
            .when(ix == list.pick, |d| d.bg(c.bg_active))
            .hover(move |s| s.bg(c.bg_hover))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.complete_filter(ix, window, cx);
            }));
        let d = match row {
            FilterSuggestion::Member {
                id,
                username,
                label: name,
            } => d
                .child(
                    Avatar::new(name.to_string(), px(22.))
                        .picture(names.picture(*id, Spot("search-person", id.get()))),
                )
                .child(label(name.to_string()))
                .child(note(format!("@{username}").into())),
            FilterSuggestion::Channel { name, kind, .. } => d
                .child(
                    icon(kind_label(*kind).0)
                        .size(px(16.))
                        .text_color(c.channel_icon),
                )
                .child(label(name.to_string())),
            FilterSuggestion::Value(v) => d.child(label((*v).to_owned())),
            FilterSuggestion::Word(w) => d
                .child(
                    div()
                        .flex_none()
                        .w(px(78.))
                        .font_family(MONO_FONT)
                        .text_color(c.text_link)
                        .child(format!("{w}:")),
                )
                .child(label(Text::new(hint(w)).resolve().to_string())),
        };
        children.push(d.into_any_element());
    }
    Some(
        deferred(
            anchored()
                .position_mode(AnchoredPositionMode::Local)
                .position(point(px(0.), px(32.)))
                .snap_to_window()
                .child(
                    popup(&t)
                        .debug_selector(|| "filter-list".into())
                        .w(px(372.))
                        .p(t.space.s2)
                        .flex()
                        .flex_col()
                        .text_size(t.text.sm)
                        .child(
                            div()
                                .id("filter-rows")
                                .max_h(px(380.))
                                .overflow_y_scroll()
                                .flex()
                                .flex_col()
                                .children(children)
                                .with_bar_of(&list.scroll, Bar::List),
                        )
                        .child(
                            key_line(shell, cx)
                                .mt(t.space.s1)
                                .pt(t.space.s2)
                                .border_t_1()
                                .border_color(c.border),
                        ),
                ),
        )
        .with_priority(1)
        .into_any_element(),
    )
}
