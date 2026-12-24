//! SEARCH MESSAGES under the JUMP TO list (`docs/design.md` UI-09): the row
//! that searches the messages for what is typed, by a click, the arrow keys
//! or Ctrl+Enter, and the filters that start such a search.

use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement as _, Keystroke, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, px,
};
use owncord_ui::kit::{IconName, icon};
use owncord_ui::{Key, Text, Theme, UserText};
use owncord_viewmodel::is_searchable;

use super::search::{ROW_H, heading};
use super::search_panel::SearchMode;
use super::shell::ServerShell;

/// The filters offered; a click adds one to the words.
const FILTERS: [&str; 5] = ["from:", "in:", "has:image", "before:", "pinned:true"];

impl ServerShell {
    /// Whether the list under the field ends with the row that searches the
    /// messages: something is typed, and a server is open to search.
    pub(super) fn offers_message_search(&self, cx: &gpui::App) -> bool {
        !self.search.value(cx).trim().is_empty() && self.session(cx).is_some()
    }

    /// Enter in the field while it jumps: opens the picked place, or
    /// searches the messages when that row is picked (the only one when no
    /// place matches).
    pub(super) fn submit_jump(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let places = self.jump_results(cx).len();
        if self.search_pick >= places && self.offers_message_search(cx) {
            self.search_typed(window, cx);
        } else {
            self.open_jump(self.search_pick, window, cx);
        }
    }

    /// Ctrl+Enter in the field while it jumps; `false` leaves the key alone.
    pub(super) fn search_typed_key(
        &mut self,
        k: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let m = &k.modifiers;
        let ours = k.key == "enter" && m.secondary(cx) && !m.shift && !m.alt;
        if !ours
            || self.search_mode != SearchMode::Jump
            || !self.search.is_focused(window, cx)
            || self.search.is_composing(cx)
            || !self.offers_message_search(cx)
        {
            return false;
        }
        self.search_typed(window, cx);
        true
    }

    /// Searches the messages for what is typed; the field stays with the
    /// words, now for messages.
    fn search_typed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search_pick = 0;
        self.set_search_mode(SearchMode::Messages, window, cx);
        self.search.focus(window, cx);
        self.search_messages(window, cx);
    }

    /// Searches the messages for the words in the field, or says that they
    /// are too few.
    pub(super) fn search_messages(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.search.value(cx).trim().to_owned();
        if is_searchable(&text) {
            self.search_suggest = None;
            self.start_search(text, cx);
        } else {
            // The line under the filter list says so.
            self.refresh_search_suggest(window, cx);
            self.search_short = !text.is_empty();
        }
        cx.notify();
    }

    /// Adds `filter` to the words and goes on with a message search.
    fn add_filter(&mut self, filter: &str, window: &mut Window, cx: &mut Context<Self>) {
        let typed = self.search.value(cx);
        let words = format!("{} {filter}", typed.trim());
        self.set_search_mode(SearchMode::Messages, window, cx);
        self.search.set_value(words.trim().to_owned(), window, cx);
        self.search.focus(window, cx);
        self.refresh_search_suggest(window, cx);
        cx.notify();
    }
}

/// The part under the JUMP TO list, `None` while nothing is typed; `picked`
/// when the arrow keys are on its row.
pub(super) fn message_search(
    shell: &ServerShell,
    picked: bool,
    cx: &mut Context<ServerShell>,
) -> Option<AnyElement> {
    if !shell.offers_message_search(cx) {
        return None;
    }
    let t = *Theme::of(cx);
    let c = t.colors;
    let words = shell.search.value(cx).trim().to_owned();
    let row = div()
        .id("search-messages")
        .debug_selector(|| "search-messages".into())
        .h(px(ROW_H))
        .px(t.space.s3)
        .rounded(t.radius.sm)
        .flex()
        .items_center()
        .gap(t.space.s2)
        .cursor_pointer()
        .when(picked, |d| d.bg(c.bg_active))
        .hover(move |s| s.bg(c.bg_hover))
        .on_click(cx.listener(|this, _, window, cx| this.search_typed(window, cx)))
        .child(
            icon(IconName::Search)
                .size(px(14.))
                .text_color(c.text_muted),
        )
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_color(c.header_primary)
                .child(UserText::new(format!("\u{201c}{words}\u{201d}")).0),
        )
        .child(
            div()
                .flex_none()
                .text_size(t.text.xs)
                .text_color(c.text_muted)
                .child(Text::new(Key::SearchInServer).resolve()),
        )
        .child(
            div()
                .flex_none()
                .ml_auto()
                .px(t.space.s2)
                .rounded(t.radius.sm)
                .border_1()
                .border_color(c.border_control)
                .text_size(t.text.xs)
                .text_color(c.text_muted)
                .child(Text::new(Key::SearchMessagesKey).resolve()),
        );
    let filters = FILTERS.map(|filter| {
        div()
            .id(filter)
            .debug_selector(move || format!("search-add-{filter}"))
            .px(t.space.s3)
            .py(px(2.))
            .rounded_full()
            .border_1()
            .border_color(c.border_control)
            .bg(c.bg_input)
            .cursor_pointer()
            .hover(move |s| s.bg(c.bg_hover))
            .text_color(c.text_normal)
            .on_click(cx.listener(move |this, _, window, cx| this.add_filter(filter, window, cx)))
            .child(filter)
    });
    Some(
        div()
            .pt(t.space.s2)
            .flex()
            .flex_col()
            .child(heading(Key::SearchMessagesHeading, &t))
            .child(row)
            .child(
                div()
                    .px(t.space.s3)
                    .py(t.space.s2)
                    .flex()
                    .flex_wrap()
                    .gap(t.space.s1)
                    .children(filters),
            )
            .child(
                div()
                    .pt(t.space.s2)
                    .px(t.space.s3)
                    .border_t_1()
                    .border_color(c.border)
                    .text_size(t.text.xs)
                    .text_color(c.text_faint)
                    .child(Text::new(Key::SearchKeys).resolve()),
            )
            .into_any_element(),
    )
}
