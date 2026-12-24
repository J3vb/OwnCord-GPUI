//! The settings where the menu and the page do not fit side by side (UI-186):
//! the menu folds into one row with the page's name, and a press of it opens
//! the whole list over the page.

use gpui::{
    App, Context, Div, Global, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, px,
};
use owncord_ui::kit::{IconName, icon};
use owncord_ui::scroll_bar::{Bar, WithBar as _};
use owncord_ui::{Text, Theme, pressable};
use owncord_viewmodel::{SettingsGroup, SettingsTab};

use crate::SettingsWindow;
use crate::pages::tab_label;
use crate::window::tab_row;

/// The least width of the settings window for the menu beside the page: the
/// profile's fields next to their preview need it, and so do a date format
/// and its label.
const WIDE: f32 = 820.;
/// The least width for the list in two columns and a search field in the
/// title bar.
const TWO_COLUMNS: f32 = 480.;
/// What the settings window has beside the rows of a page that stands alone:
/// its own edges, the page's and a section's.
pub(crate) const BESIDE_ROWS: f32 = 64.;

/// How much the settings window has beside each other.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Room {
    /// One column, for the list of pages too.
    Tight,
    /// The page alone; the list of pages has two columns.
    Narrow,
    /// The menu and the page.
    Wide,
}

impl Global for Room {}

impl Room {
    fn of(width: f32) -> Self {
        if width < TWO_COLUMNS {
            Self::Tight
        } else if width < WIDE {
            Self::Narrow
        } else {
            Self::Wide
        }
    }

    /// The room at the last draw of the settings window.
    pub(crate) fn get(cx: &App) -> Self {
        cx.try_global::<Self>().copied().unwrap_or(Self::Wide)
    }
}

/// Whether the page stands alone, with a row's control under its label.
pub(crate) fn narrow(cx: &App) -> bool {
    Room::get(cx) < Room::Wide
}

/// Whether there is room for one column only.
pub(crate) fn tight(cx: &App) -> bool {
    Room::get(cx) == Room::Tight
}

impl SettingsWindow {
    /// Before a draw `width` wide: the pages ask for the room through the
    /// app, as their rows do not know the window.
    pub(crate) fn measure(&mut self, width: f32, window: &mut Window, cx: &mut Context<Self>) {
        let room = Room::of(width);
        if Room::get(cx) != room {
            cx.set_global(room);
        }
        if room == Room::Wide {
            self.menu_open = false;
        }
        // An empty search field folds back into its icon once it is left.
        if self.query.is_empty() && !self.search.is_focused(window, cx) {
            self.search_open = false;
        }
        if let Some(tab) = self.menu_enter.take() {
            // The rows are there once this frame is drawn.
            cx.defer_in(window, move |this, window, cx| {
                this.tab_rows.focus(&tab_row(tab), window, cx);
            });
        }
    }

    /// Puts the keyboard in the search field.
    pub(crate) fn find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search_open = true;
        self.search.focus_all(window, cx);
        cx.notify();
    }

    /// Opens the list of pages with the keyboard on `tab`.
    pub(crate) fn open_menu(&mut self, tab: SettingsTab, cx: &mut Context<Self>) {
        self.menu_open = true;
        self.menu_enter = Some(tab);
        cx.notify();
    }

    /// Folds the list of pages, if it is open; the keyboard goes to the row
    /// it folds into.
    pub(crate) fn fold_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.menu_open) {
            window.focus(&self.menu_focus, cx);
            cx.notify();
        }
    }

    /// Folds the list of pages, which would cover the page that is asked
    /// for. Words that are typed go on into the search field.
    pub(crate) fn uncover(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.search.is_focused(window, cx) {
            self.menu_open = false;
            cx.notify();
        } else {
            self.fold_menu(window, cx);
        }
    }

    /// Shows `tab`, picked in the menu or in its open list.
    pub(crate) fn pick(&mut self, tab: SettingsTab, window: &mut Window, cx: &mut Context<Self>) {
        if narrow(cx) {
            // Before a question about unsaved edits, which gives the keyboard
            // back to where it was.
            self.menu_open = false;
            window.focus(&self.menu_focus, cx);
        }
        self.show(tab, window, cx);
    }

    /// The keyboard went from the list to a control of the page, which the
    /// list would cover.
    pub(crate) fn left_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let stays = self.menu_focus.is_focused(window)
            || self.focus.is_focused(window)
            || self.search.is_focused(window, cx)
            || self.list_focus.contains_focused(window, cx);
        if self.menu_open && !stays {
            self.menu_open = false;
            cx.notify();
        }
    }

    /// The row the menu folded into, and `page` under it.
    pub(crate) fn folded(
        &self,
        tab: SettingsTab,
        page: impl IntoElement,
        cx: &mut Context<Self>,
    ) -> Div {
        // The list is drawn over the page, but Tab goes through it first.
        let page = div()
            .tab_group()
            .tab_index(1)
            .tab_stop(false)
            .size_full()
            .flex()
            .flex_col()
            .child(page);
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(self.menu_row(tab, cx))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(page)
                    .when(self.menu_open, |d| {
                        let beside = div()
                            .id("settings-menu-outside")
                            .absolute()
                            .inset_0()
                            .occlude()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.fold_menu(window, cx);
                            }));
                        d.child(beside).child(self.menu_list(tab, cx))
                    }),
            )
    }

    fn menu_row(&self, tab: SettingsTab, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = *Theme::of(cx);
        let c = t.colors;
        let open = self.menu_open;
        let arrow = if open {
            IconName::ChevronUp
        } else {
            IconName::ChevronDown
        };
        pressable(div().id("settings-menu"), cx)
            .track_focus(&self.menu_focus)
            .debug_selector(|| "settings-menu".into())
            .relative()
            .flex_none()
            .h(px(44.))
            .px(px(14.))
            .flex()
            .items_center()
            .gap(px(10.))
            .border_b_1()
            .border_color(c.border)
            .bg(if open { c.bg_active } else { c.bg_input })
            .hover(move |s| s.bg(if open { c.bg_active } else { c.bg_hover }))
            .text_color(c.text_normal)
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, window, cx| {
                if this.menu_open {
                    this.fold_menu(window, cx);
                } else {
                    this.open_menu(tab, cx);
                }
            }))
            .child(
                div()
                    .absolute()
                    .left_0()
                    .top_0()
                    .bottom_0()
                    .w(px(3.))
                    .bg(c.accent_text),
            )
            .child(icon(IconName::Menu).size(px(18.)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(t.text.md)
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(c.header_primary)
                    .child(Text::new(tab_label(tab)).resolve()),
            )
            .child(icon(arrow).size(px(18.)))
    }

    /// The whole menu: the user's own pages and the way out, then the app's
    /// pages beside them or, in one column, between them.
    fn menu_list(&self, tab: SettingsTab, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = *Theme::of(cx);
        let c = t.colors;
        let tabs = self.visible_tabs(cx);
        self.tab_rows.begin();
        let mut first = vec![self.who(cx).into_any_element()];
        first.extend(self.group_rows(SettingsGroup::User, &tabs, tab, cx));
        let app = self.group_rows(SettingsGroup::App, &tabs, tab, cx);
        self.tab_rows.end(Some(&tab_row(tab)));
        if tabs.is_empty() {
            first.push(Self::no_match(cx));
        }
        let foot = self.menu_foot(cx);
        let columns = if tight(cx) {
            first.extend(app);
            first.extend(foot);
            vec![first]
        } else {
            first.extend(foot);
            vec![first, app]
        };
        div()
            .tab_group()
            .id("settings-menu-list")
            .debug_selector(|| "settings-menu-list".into())
            .track_focus(&self.list_focus)
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .max_h_full()
            .occlude()
            .overflow_y_scroll()
            .on_key_down(cx.listener(Self::nav_key))
            .border_b_1()
            .border_color(c.border)
            .bg(c.bg_secondary)
            .shadow_lg()
            // As high as its columns, so that all of them scrolls.
            .child(
                div()
                    .p(px(10.))
                    .flex()
                    .gap(px(14.))
                    .children(columns.into_iter().map(|rows| {
                        let column = div().flex_1().min_w_0().flex().flex_col();
                        column.children(rows)
                    })),
            )
            .with_bar_of(self.tab_rows.scroll(), Bar::List)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_menu_folds_below_its_width() {
        assert_eq!(Room::of(1050.), Room::Wide);
        assert_eq!(Room::of(WIDE), Room::Wide);
        assert_eq!(Room::of(640.), Room::Narrow);
        assert_eq!(Room::of(320.), Room::Tight);
    }
}
