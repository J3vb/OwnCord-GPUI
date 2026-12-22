//! The reaction picker (UI-27): a search field, the category bar, the emoji
//! in an 8-column grid with a heading per category, and the hovered emoji's
//! name at the bottom. It opens from a message's + chip, the hover bar's
//! React button and the menu's Add Reaction, where the pointer was. A pick
//! reacts (or takes the viewer's reaction back) and closes the picker;
//! Shift keeps it open. The arrow keys move through the grid while the
//! search field keeps the focus; Enter picks the emoji they are on, else
//! the first one shown, and Escape closes.
//! Contents as the current client's `EmojiPicker.ts`; the server's own
//! emoji join once they are drawn anywhere.

use std::ops::Range;
use std::rc::Rc;

use gpui::{
    Anchor, AnchoredPositionMode, App, AppContext as _, Context, ElementId, Entity, FocusHandle,
    FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Point, Render,
    ScrollStrategy, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription,
    UniformListScrollHandle, WeakEntity, Window, anchored, deferred, div,
    prelude::FluentBuilder as _, px, uniform_list,
};
use owncord_client::types::{ChannelId, MessageId, WindowKey};
use owncord_ui::kit::{IconName, icon, tooltip};
use owncord_ui::{FieldEvent, Key, Text, TextField, Theme};
use owncord_viewmodel::{EmojiCatalog, EmojiGroup, ViewModels};

use super::shell::ServerShell;

/// Emoji per grid row.
pub(crate) const COLUMNS: usize = 8;
/// The server refuses a new emoji on a message that already has this many.
pub(crate) const MAX_DISTINCT_REACTIONS: usize = 20;
const CELL: f32 = 40.;
const WIDTH: f32 = CELL * COLUMNS as f32 + 16.;

/// A heading of the grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Section {
    Recent,
    Group(EmojiGroup),
}

impl Section {
    fn key(self) -> Key {
        match self {
            Self::Recent => Key::EmojiRecent,
            Self::Group(g) => match g {
                EmojiGroup::Smileys => Key::EmojiSmileys,
                EmojiGroup::People => Key::EmojiPeople,
                EmojiGroup::Nature => Key::EmojiNature,
                EmojiGroup::Food => Key::EmojiFood,
                EmojiGroup::Travel => Key::EmojiTravel,
                EmojiGroup::Activities => Key::EmojiActivities,
                EmojiGroup::Objects => Key::EmojiObjects,
                EmojiGroup::Symbols => Key::EmojiSymbols,
                EmojiGroup::Flags => Key::EmojiFlags,
            },
        }
    }

    fn icon(self) -> IconName {
        match self {
            Self::Recent => IconName::Clock,
            Self::Group(g) => match g {
                EmojiGroup::Smileys => IconName::FaceSlightlySmiling,
                EmojiGroup::People => IconName::Hand,
                EmojiGroup::Nature => IconName::Leaf,
                EmojiGroup::Food => IconName::Pizza,
                EmojiGroup::Travel => IconName::Car,
                EmojiGroup::Activities => IconName::Gamepad2,
                EmojiGroup::Objects => IconName::Lightbulb,
                EmojiGroup::Symbols => IconName::Heart,
                EmojiGroup::Flags => IconName::Flag,
            },
        }
    }

    fn id(self) -> &'static str {
        match self {
            Self::Recent => "recent",
            Self::Group(g) => match g {
                EmojiGroup::Smileys => "smileys",
                EmojiGroup::People => "people",
                EmojiGroup::Nature => "nature",
                EmojiGroup::Food => "food",
                EmojiGroup::Travel => "travel",
                EmojiGroup::Activities => "activities",
                EmojiGroup::Objects => "objects",
                EmojiGroup::Symbols => "symbols",
                EmojiGroup::Flags => "flags",
            },
        }
    }
}

/// One row of the grid: a heading, or up to [`COLUMNS`] emoji.
#[derive(Debug, Clone, PartialEq, Eq)]
enum GridRow {
    Heading(Section),
    Cells(Range<usize>),
}

/// What the grid shows: the emoji and their rows.
#[derive(Debug, Default)]
struct Grid {
    cells: Vec<SharedString>,
    rows: Vec<GridRow>,
}

impl Grid {
    /// The sections with headings, or the hits of `query` without any.
    fn build(query: &str, recent: &[std::sync::Arc<str>]) -> Self {
        let catalog = EmojiCatalog::get();
        let mut g = Self::default();
        if !query.trim().is_empty() {
            let hits: Vec<SharedString> = catalog
                .search(query)
                .into_iter()
                .map(|e| SharedString::new_static(e.ch))
                .collect();
            g.push(None, hits);
            return g;
        }
        if !recent.is_empty() {
            let list = recent
                .iter()
                .map(|e| SharedString::from(e.clone()))
                .collect();
            g.push(Some(Section::Recent), list);
        }
        for (group, list) in catalog.groups() {
            let cells = list
                .iter()
                .map(|e| SharedString::new_static(e.ch))
                .collect();
            g.push(Some(Section::Group(group)), cells);
        }
        g
    }

    fn push(&mut self, heading: Option<Section>, cells: Vec<SharedString>) {
        if cells.is_empty() {
            return;
        }
        if let Some(h) = heading {
            self.rows.push(GridRow::Heading(h));
        }
        let start = self.cells.len();
        self.cells.extend(cells);
        let end = self.cells.len();
        let mut at = start;
        while at < end {
            let next = (at + COLUMNS).min(end);
            self.rows.push(GridRow::Cells(at..next));
            at = next;
        }
    }

    /// The emoji an arrow key goes to from `at` (none: still in the search
    /// field), with its row. Up from the first row goes back to the field.
    /// `None` when the key stays with the field.
    fn step(&self, at: Option<usize>, key: &str) -> Option<Option<(usize, usize)>> {
        let rows = || {
            (self.rows.iter().enumerate()).filter_map(|(ix, r)| match r {
                GridRow::Cells(c) => Some((ix, c.clone())),
                GridRow::Heading(_) => None,
            })
        };
        let row_of = |n: usize| rows().find(|(_, c)| c.contains(&n));
        let Some(n) = at else {
            let (ix, first) = rows().next()?;
            return (key == "down").then_some(Some((first.start, ix)));
        };
        let (row, cells) = row_of(n)?;
        let in_row = |(ix, c): (usize, Range<usize>)| {
            let column = n - cells.start;
            ((c.start + column).min(c.end - 1), ix)
        };
        let to = match key {
            "down" => rows().find(|(ix, _)| *ix > row).map(in_row),
            "up" => return Some(rows().take_while(|(ix, _)| *ix < row).last().map(in_row)),
            "left" => n.checked_sub(1).and_then(|n| Some((n, row_of(n)?.0))),
            "right" => row_of(n + 1).map(|(ix, _)| (n + 1, ix)),
            _ => return None,
        };
        Some(Some(to.unwrap_or((n, row))))
    }

    fn heading_row(&self, section: Section) -> Option<usize> {
        self.rows
            .iter()
            .position(|r| *r == GridRow::Heading(section))
    }
}

/// The open picker.
pub struct ReactionPicker {
    shell: WeakEntity<ServerShell>,
    models: Entity<ViewModels>,
    channel: ChannelId,
    message: MessageId,
    at: Point<Pixels>,
    search: TextField,
    grid: Rc<Grid>,
    hovered: Option<SharedString>,
    /// The emoji the arrow keys are on.
    active: Option<usize>,
    scroll: UniformListScrollHandle,
    _typing: Subscription,
}

/// The open picker as the shell keeps it: the view, its search field and
/// what had focus before it.
pub(crate) struct OpenPicker {
    view: Entity<ReactionPicker>,
    search: TextField,
    back: Option<FocusHandle>,
}

impl ReactionPicker {
    /// Opens a picker for `message` at the window point `at`, its search
    /// field focused.
    pub(crate) fn open(
        shell: WeakEntity<ServerShell>,
        models: Entity<ViewModels>,
        channel: ChannelId,
        message: MessageId,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<Self> {
        let search = TextField::new(Text::new(Key::EmojiSearch), false, window, cx);
        let picker = cx.new(|cx| {
            let typing = search.subscribe(window, cx, |this: &mut Self, ev, window, cx| match ev {
                FieldEvent::Changed => this.rebuild(true, cx),
                FieldEvent::Submit => {
                    let at = this.active.unwrap_or(0);
                    if let Some(emoji) = this.grid.cells.get(at).cloned() {
                        this.pick(emoji, false, window, cx);
                    }
                }
            });
            let mut p = Self {
                shell,
                models,
                channel,
                message,
                at,
                search: search.clone(),
                grid: Rc::default(),
                hovered: None,
                active: None,
                scroll: UniformListScrollHandle::new(),
                _typing: typing,
            };
            p.rebuild(true, cx);
            p
        });
        search.focus(window, cx);
        picker
    }

    /// The message it reacts to.
    pub fn message(&self) -> MessageId {
        self.message
    }

    /// The emoji shown, in order (tests).
    pub fn shown(&self) -> Vec<SharedString> {
        self.grid.cells.clone()
    }

    /// The emoji the arrow keys are on (tests).
    pub fn active(&self) -> Option<usize> {
        self.active
    }

    /// The headings shown, in order (tests).
    pub fn headings(&self) -> Vec<&'static str> {
        self.grid
            .rows
            .iter()
            .filter_map(|r| match r {
                GridRow::Heading(s) => Some(s.id()),
                GridRow::Cells(_) => None,
            })
            .collect()
    }

    /// Builds the grid again (a new search, or a new Recent row); `to_top`
    /// scrolls back to the start, else the grid stays where it is.
    fn rebuild(&mut self, to_top: bool, cx: &mut Context<Self>) {
        let query = self.search.value(cx);
        let recent = self.models.read(cx).recent_emoji.read(cx).list().to_vec();
        self.grid = Rc::new(Grid::build(&query, &recent));
        self.active = None;
        if to_top {
            self.hovered = None;
            self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        }
        cx.notify();
    }

    /// An arrow key; returns whether it moved through the grid.
    fn arrow(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        let Some(to) = self.grid.step(self.active, key) else {
            return false;
        };
        self.active = to.map(|(n, _)| n);
        self.hovered = None;
        // Back in the field: the heading over the first row shows again.
        let row = to.map_or(0, |(_, row)| row);
        self.scroll.scroll_to_item(row, ScrollStrategy::Nearest);
        cx.notify();
        true
    }

    /// A category button: back to the whole set, at that heading.
    fn jump(&mut self, section: Section, window: &mut Window, cx: &mut Context<Self>) {
        if !self.search.value(cx).is_empty() {
            // Clearing the field rebuilds the grid through its change event.
            self.search.set_value("", window, cx);
            self.rebuild(true, cx);
        }
        if let Some(row) = self.grid.heading_row(section) {
            self.scroll.scroll_to_item(row, ScrollStrategy::Top);
        }
        cx.notify();
    }

    /// Reacts with `emoji` (or takes the viewer's reaction back) and closes,
    /// unless `keep_open`.
    fn pick(
        &mut self,
        emoji: SharedString,
        keep_open: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (channel, message) = (self.channel, self.message);
        let emoji = emoji.to_string();
        self.models.update(cx, |m, cx| {
            m.recent_emoji.update(cx, |r, cx| {
                r.used(&emoji);
                cx.notify();
            });
        });
        let row = self.models.update(cx, |m, cx| {
            let w = m.window(WindowKey(channel), cx);
            w.read(cx).row_by_id(message).map(|r| r.row.clone())
        });
        let mine = row
            .as_ref()
            .and_then(|r| r.reactions.iter().find(|x| *x.emoji == *emoji))
            .map(|x| x.me);
        let full = row
            .as_ref()
            .is_some_and(|r| r.reactions.len() >= MAX_DISTINCT_REACTIONS);
        let send = row.is_some() && (mine.is_some() || !full);
        if keep_open {
            // The pick joins the Recent row at once.
            self.rebuild(false, cx);
        }
        drop(self.shell.update(cx, |s, cx| {
            if send {
                s.toggle_reaction(channel, message, emoji, mine == Some(true), cx);
            }
            if !keep_open {
                s.close_reaction_picker(window, cx);
            }
        }));
    }

    fn hover(&mut self, emoji: SharedString, on: bool, cx: &mut Context<Self>) {
        if on {
            self.hovered = Some(emoji);
            self.active = None;
        } else if self.hovered.as_ref() == Some(&emoji) {
            self.hovered = None;
        }
        cx.notify();
    }
}

impl Render for ReactionPicker {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let me = cx.entity().downgrade();
        let has_recent = !self.models.read(cx).recent_emoji.read(cx).list().is_empty();
        let sections = has_recent
            .then_some(Section::Recent)
            .into_iter()
            .chain(EmojiCatalog::get().groups().map(|(g, _)| Section::Group(g)));
        let bar = div()
            .flex()
            .gap(px(2.))
            .px(t.space.s2)
            .py(t.space.s1)
            .border_b_1()
            .border_color(c.border)
            .children(sections.map(|s| {
                let name = Text::new(s.key()).resolve();
                div()
                    .id(ElementId::Name(format!("emoji-cat-{}", s.id()).into()))
                    .debug_selector(move || format!("emoji-cat-{}", s.id()))
                    .size(px(28.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(t.radius.sm)
                    .cursor_pointer()
                    .text_color(c.text_muted)
                    .hover(move |d| d.bg(c.bg_hover).text_color(c.text_normal))
                    .tooltip(tooltip(name))
                    .child(icon(s.icon()).size(px(18.)))
                    .on_click(cx.listener(move |this, _, window, cx| this.jump(s, window, cx)))
            }));

        let grid = Rc::clone(&self.grid);
        let (hovered, active) = (self.hovered.clone(), self.active);
        let rows = grid.rows.len();
        let list = if rows == 0 {
            div()
                .debug_selector(|| "emoji-empty".into())
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_color(c.text_muted)
                .child(Text::new(Key::EmojiEmpty).resolve())
                .into_any_element()
        } else {
            let me = me.clone();
            uniform_list("emoji-grid", rows, move |range, _window, cx| {
                let t = *Theme::of(cx);
                let c = t.colors;
                range
                    .map(|ix| match &grid.rows[ix] {
                        GridRow::Heading(s) => div()
                            .h(px(CELL))
                            .px(t.space.s1)
                            .flex()
                            .items_end()
                            .pb(t.space.s1)
                            .text_size(t.text.xs)
                            .font_weight(FontWeight::BOLD)
                            .text_color(c.text_muted)
                            .child(Text::new(s.key()).resolve().to_uppercase())
                            .into_any_element(),
                        GridRow::Cells(r) => div()
                            .h(px(CELL))
                            .flex()
                            .children(r.clone().map(|n| {
                                let emoji = grid.cells[n].clone();
                                let (me_h, me_c) = (me.clone(), me.clone());
                                let (e_h, e_c) = (emoji.clone(), emoji.clone());
                                div()
                                    .id(ElementId::NamedInteger("emoji".into(), n as u64))
                                    .debug_selector(move || format!("emoji-{n}"))
                                    .size(px(CELL))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(t.radius.sm)
                                    .cursor_pointer()
                                    .text_size(px(24.))
                                    .hover(move |d| d.bg(c.bg_hover))
                                    .when(active == Some(n), |d| {
                                        d.bg(c.bg_hover).border_2().border_color(c.accent)
                                    })
                                    .on_hover(move |on, _, cx| {
                                        drop(
                                            me_h.update(cx, |p, cx| p.hover(e_h.clone(), *on, cx)),
                                        );
                                    })
                                    .on_click(move |ev, window, cx| {
                                        let keep = ev.modifiers().shift;
                                        drop(me_c.update(cx, |p, cx| {
                                            p.pick(e_c.clone(), keep, window, cx);
                                        }));
                                    })
                                    .child(emoji)
                            }))
                            .into_any_element(),
                    })
                    .collect::<Vec<_>>()
            })
            .track_scroll(&self.scroll)
            .flex_1()
            .px(t.space.s2)
            .into_any_element()
        };

        let preview = hovered.or_else(|| self.grid.cells.get(active.unwrap_or(0)).cloned());
        let preview_name = preview
            .as_ref()
            .and_then(|e| EmojiCatalog::get().find(e))
            .map(|e| SharedString::from(format!(":{}:", e.name())));
        let footer = div()
            .debug_selector(|| "emoji-preview".into())
            .h(px(40.))
            .px(t.space.s3)
            .flex()
            .items_center()
            .gap(t.space.s2)
            .border_t_1()
            .border_color(c.border)
            .text_size(t.text.sm)
            .text_color(c.text_normal)
            .when_some(preview, |d, e| d.child(div().text_size(px(22.)).child(e)))
            .when_some(preview_name, |d, n| d.child(n));

        deferred(
            anchored()
                .position_mode(AnchoredPositionMode::Window)
                .anchor(Anchor::TopLeft)
                .position(self.at)
                .snap_to_window_with_margin(px(8.))
                .child(
                    div()
                        .id("emoji-picker")
                        .debug_selector(|| "emoji-picker".into())
                        .occlude()
                        .w(px(WIDTH))
                        .h(px(420.))
                        .flex()
                        .flex_col()
                        .rounded(t.radius.md)
                        .bg(c.bg_secondary)
                        .border_1()
                        .border_color(c.border)
                        .shadow_lg()
                        .on_mouse_down_out(move |_, window, cx| {
                            drop(me.update(cx, |p, cx| {
                                drop(
                                    p.shell
                                        .update(cx, |s, cx| s.close_reaction_picker(window, cx)),
                                );
                            }));
                        })
                        .child(
                            div()
                                .p(t.space.s2)
                                .child(self.search.render("emoji-search".into())),
                        )
                        .child(bar)
                        .child(list)
                        .child(footer),
                ),
        )
        .with_priority(2)
    }
}

impl ServerShell {
    /// Opens the reaction picker for `message` where the pointer is,
    /// closing any other.
    pub fn open_reaction_picker(
        &mut self,
        channel: ChannelId,
        message: MessageId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let at = window.mouse_position();
        let back = window.focused(cx);
        let view = ReactionPicker::open(
            cx.entity().downgrade(),
            self.models.clone(),
            channel,
            message,
            at,
            window,
            cx,
        );
        let search = view.read(cx).search.clone();
        self.reaction_picker = Some(OpenPicker { view, search, back });
        cx.notify();
    }

    /// Closes the reaction picker, giving focus back to what had it
    /// before. Returns whether it was open.
    pub fn close_reaction_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(open) = self.reaction_picker.take() else {
            return false;
        };
        // Only while the picker still holds focus: a click elsewhere keeps
        // its own target.
        if let Some(back) = open.back.filter(|_| open.search.is_focused(window, cx)) {
            back.focus(window, cx);
        }
        cx.notify();
        true
    }

    /// An arrow key while the picker's search field has the focus. Returns
    /// whether it moved through the emoji.
    pub(super) fn reaction_picker_key(
        &mut self,
        key: &str,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(open) = &self.reaction_picker else {
            return false;
        };
        if !open.search.is_focused(window, cx) || open.search.is_composing(cx) {
            return false;
        }
        open.view.clone().update(cx, |p, cx| p.arrow(key, cx))
    }

    /// The open picker (tests).
    pub fn reaction_picker(&self) -> Option<&Entity<ReactionPicker>> {
        self.reaction_picker.as_ref().map(|o| &o.view)
    }
}

#[cfg(test)]
mod tests {
    use super::{COLUMNS, Grid, Section};

    #[test]
    fn arrow_keys_skip_headings_and_keep_to_short_rows() {
        let mut g = Grid::default();
        // Rows: heading 0, 0..8 in row 1, 8..10 in row 2; heading 3, 10..12
        // in row 4.
        g.push(Some(Section::Recent), vec!["x".into(); COLUMNS + 2]);
        g.push(Some(Section::Recent), vec!["y".into(); 2]);
        assert_eq!(g.step(None, "down"), Some(Some((0, 1))));
        assert_eq!(g.step(None, "up"), None);
        assert_eq!(g.step(Some(6), "down"), Some(Some((9, 2))));
        assert_eq!(g.step(Some(9), "right"), Some(Some((10, 4))));
        assert_eq!(g.step(Some(9), "down"), Some(Some((11, 4))));
        assert_eq!(g.step(Some(11), "down"), Some(Some((11, 4))));
        assert_eq!(g.step(Some(11), "right"), Some(Some((11, 4))));
        assert_eq!(g.step(Some(10), "up"), Some(Some((8, 2))));
        assert_eq!(g.step(Some(3), "up"), Some(None));
        assert_eq!(g.step(Some(3), "a"), None);
        assert_eq!(Grid::default().step(None, "down"), None);
    }
}
