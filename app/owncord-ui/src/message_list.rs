//! `MessageList` (section 10.3): one conversation's rows on GPUI's
//! variable-height `ListState`, instantiable per conversation (main pane,
//! thread, DM popup, search results).
//!
//! What it adds to `ListState` (section 8, "Message list"):
//! - The window's [`ListChange`]s become splices (rows came or went) and
//!   remeasures (rows changed in place), so the reader never moves (G-220).
//! - Its own scroll anchor, `(MessageKey, offset)`, kept across a
//!   [`ListChange::Reset`] (a revalidation snapshot), which drops
//!   `ListState`'s own anchor. At the live edge the list follows the tail.
//! - History paging requests as [`MessageListEvent`]s when the reader nears
//!   either end of what the window holds; the feature turns them into
//!   client commands (this crate never calls the client).
//! - A wheel while older history loads and a "Couldn't load messages." note
//!   with Retry where a read failed, both over the rows, so none moves.
//! - Its empty states (UI-07): placeholder rows while the first rows load,
//!   and the owner's start view once the window holds the whole, empty,
//!   history.

mod bar;

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use crate::message_row::RowLook;
use crate::theme::{Theme, ThemeTokens};
use gpui::{
    AnyElement, App, Context, Div, Entity, EventEmitter, FocusHandle, InteractiveElement as _,
    IntoElement, ListAlignment, ListOffset, ListState, ParentElement as _, Pixels, Render,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, canvas, div, list, point,
    px,
};
use owncord_client::types::{HistoryEdge, JumpLanding, MessageId, MessageKey};
use owncord_viewmodel::{ListChange, MessageWindow, WindowRow};

use crate::kit::spinner;
use crate::text::{Key, Text};

mod full_window;
mod items;
mod kept_line;

use items::Items;

/// Rows from an end of the held rows at which the next page is asked for.
/// A page is 100 rows, so the reader never reaches the end of a loaded page
/// on an ordinary fling while the next one loads.
pub const PAGE_AHEAD_ROWS: usize = 30;

/// A page that failed is asked for again no sooner than this, so a reader
/// scrolling against an unreachable server does not send a request per
/// scroll event.
const RETRY_FAILED_AFTER: Duration = Duration::from_secs(2);

/// How far beyond the viewport rows are laid out, so a fast fling does not
/// show blank space.
const OVERDRAW: Pixels = px(800.);
/// The height of a row until it is laid out, for the scroll bar.
const USUAL_ROW: Pixels = px(44.);
/// Rows that come together as a page; fewer are soon laid out.
const PAGE_ROWS: usize = 10;

/// How much of the visible height Page Up and Page Down scroll.
const PAGE_FRACTION: f32 = 0.875;

/// What the older end says shows this close to the oldest held row: a page
/// is asked for well ahead, and most readers never see it load.
const NEAR_OLDEST: Pixels = px(400.);

/// How far above the end the reader counts as away from it.
const AWAY: Pixels = px(100.);

/// Rows kept above a message the reader jumped to, for context.
pub const JUMP_CONTEXT_ROWS: usize = 3;

/// What the list asks of its owner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MessageListEvent {
    /// The reader nears the oldest held row and older history exists.
    NeedOlder,
    /// The reader nears the newest held row of a window detached from the
    /// live tail.
    NeedNewer,
    /// The reader reached the live edge (following the tail of an attached
    /// window): loaded history can be released.
    AtLiveEdge,
    /// Whether the reader is at the live edge changed (read state).
    AtBottom(bool),
    /// The held row ([`MessageList::hold_row`]) left the window: its
    /// message was deleted, or the row was let go.
    HeldRowGone {
        /// Whether the message was deleted.
        deleted: bool,
    },
    /// A newer message than before came into view short of the live edge
    /// (reading through unread messages).
    Seen(MessageId),
    /// Whether the reader is well above the end of the held rows changed
    /// (the back-to-newest button).
    Away(bool),
    /// A jump was answered: the list scrolled to the message, or
    /// `landing` says why not.
    Jumped {
        /// The message.
        message: MessageId,
        /// How it ended.
        landing: JumpLanding,
    },
}

/// Renders one row: the window row and its index.
pub type RenderRow = Rc<dyn Fn(&WindowRow, usize, &mut Window, &mut App) -> AnyElement>;

/// Draws what an empty conversation shows ("Welcome to #name").
pub type RenderStart = Rc<dyn Fn(&mut Window, &mut App) -> AnyElement>;

/// What an empty list shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EmptyState {
    /// Rows are on their way: placeholder rows.
    Loading,
    /// The first rows could not be read: a note with Retry.
    Failed,
    /// The conversation has no message at all: the start view.
    Start,
}

/// The empty state of a window without rows; `None` when it holds rows.
pub fn empty_state(w: &MessageWindow) -> Option<EmptyState> {
    match (w.is_empty(), w.older()) {
        (false, _) => None,
        (true, HistoryEdge::End) => Some(EmptyState::Start),
        (true, HistoryEdge::Failed) => Some(EmptyState::Failed),
        (true, _) => Some(EmptyState::Loading),
    }
}

/// Which way [`MessageList::scroll_page`] goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    /// Up, to older messages.
    Older,
    /// Down, to newer messages.
    Newer,
}

/// Where the reader is, by message rather than by index or pixel.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Anchor {
    /// The row at the top of the viewport.
    pub key: MessageKey,
    /// How far into that row the viewport starts.
    pub offset: Pixels,
}

/// One conversation's message list.
pub struct MessageList {
    /// The reader asked for the newest messages and has not moved since:
    /// the page that brings them is shown at its end.
    to_end: bool,
    /// The row the list keeps drawing because it has the focus.
    held: Option<(MessageKey, FocusHandle)>,
    window: Entity<MessageWindow>,
    list: ListState,
    items: Items,
    render_row: RenderRow,
    at_bottom: bool,
    /// The window reaches the newest message: the list may follow its end.
    attached: bool,
    away: bool,
    /// The newest message that came into view.
    seen: Option<MessageId>,
    /// Space below the last row, inside the scrolled content.
    bottom_padding: Pixels,
    /// When a `Failed` end was last asked for: (older, newer).
    retried: (Option<Instant>, Option<Instant>),
    render_start: Option<RenderStart>,
    /// How rows are drawn, shared with the row renderer.
    look: Rc<Cell<RowLook>>,
    /// The main chat's list, where Log may be drawn.
    main: bool,
    /// The list's width as last laid out.
    width: Pixels,
    /// The way the scroll bar moved the list since the last layout.
    bar_moved: Rc<Cell<Option<Page>>>,
    /// Times drawn (tests).
    draws: u64,
    _changes: Subscription,
    _theme: Subscription,
}

impl EventEmitter<MessageListEvent> for MessageList {}

impl MessageList {
    /// A list over `window`, opened at the live edge, drawing rows with
    /// `render_row`.
    pub fn new(
        window: Entity<MessageWindow>,
        render_row: RenderRow,
        cx: &mut Context<Self>,
    ) -> Self {
        let items = window.update(cx, |w, _| {
            w.take_changes();
            Items::of(w)
        });
        let attached = window.read(cx).newer() == HistoryEdge::End;
        let list = ListState::new(items.len(), ListAlignment::Bottom, OVERDRAW)
            .with_uniform_item_height(USUAL_ROW);
        list.set_follow_mode(gpui::FollowMode::Tail);
        list.scroll_to_end();
        if !attached {
            list.set_follow_mode(gpui::FollowMode::Normal);
        }
        // GPUI calls the handler with the list state borrowed (G-223): the
        // handler reads the event, never the state.
        let this = cx.entity().downgrade();
        list.set_scroll_handler(move |ev, _, cx| {
            let (shown, following) = (ev.visible_range.clone(), ev.is_following_tail);
            this.update(cx, |l, cx| {
                // The reader scrolls: no longer on the way to the newest.
                l.to_end = false;
                let (top, end) = (l.items.row(shown.start), l.items.row(shown.end));
                let view = Viewport {
                    top,
                    near_end: end.saturating_add(PAGE_AHEAD_ROWS) >= l.items.row_count(),
                    following,
                    torn: l.torn(|| top..end),
                };
                l.check_edges(view, None, cx);
            })
            .ok();
        });
        let changes = cx.observe(&window, |this, _, cx| this.apply_changes(cx));
        // Another text size or density changes every row's height.
        let drawn = |t: &ThemeTokens| (t.text, t.adjust.density);
        let mut last = cx.try_global::<Theme>().map(|t| drawn(&t.tokens));
        let theme = cx.observe_global::<Theme>(move |this, cx| {
            let now = Some(drawn(Theme::of(cx)));
            if last != now {
                last = now;
                this.settle_look(cx);
                this.remeasure_all(cx);
            }
        });
        Self {
            window,
            list,
            items,
            render_row,
            at_bottom: attached,
            attached,
            away: false,
            seen: None,
            bottom_padding: px(0.),
            retried: (None, None),
            render_start: None,
            look: Rc::default(),
            held: None,
            to_end: false,
            main: false,
            width: px(0.),
            bar_moved: Rc::default(),
            draws: 0,
            _changes: changes,
            _theme: theme,
        }
    }

    /// Sets the space below the last row. Rows carry no spacing that
    /// depends on their place, since the list caches each row's height.
    pub fn set_bottom_padding(&mut self, padding: Pixels, cx: &mut Context<Self>) {
        self.bottom_padding = padding;
        cx.notify();
    }

    /// Sets what an empty conversation shows.
    pub fn set_start_view(&mut self, render: RenderStart, cx: &mut Context<Self>) {
        self.render_start = Some(render);
        cx.notify();
    }

    /// Keeps `look` at how rows are to be drawn (the density, as far as this
    /// list has room for it): the row renderer reads it. `main` is the main
    /// chat's list.
    pub fn follow_density(&mut self, look: Rc<Cell<RowLook>>, main: bool, cx: &mut Context<Self>) {
        self.look = look;
        self.main = main;
        self.settle_look(cx);
    }

    /// Works out the look again; whether it changed.
    fn settle_look(&mut self, cx: &App) -> bool {
        let density = Theme::of(cx).adjust.density;
        let now = self.look.get().settle(density, self.main, self.width);
        self.look.replace(now) != now
    }

    /// The list was laid out `width` wide. Runs before the rows are placed,
    /// so another look shows in this same frame.
    fn laid_out(&mut self, width: Pixels, cx: &App) {
        if width != self.width {
            self.width = width;
            if self.settle_look(cx) {
                self.list.remeasure_items(0..self.list.item_count());
            }
        }
    }

    /// Times the list was drawn (tests).
    pub fn draws(&self) -> u64 {
        self.draws
    }

    /// The window shown.
    pub fn window(&self) -> &Entity<MessageWindow> {
        &self.window
    }

    /// The list state (tests and measurements drive scrolling through it).
    pub fn list_state(&self) -> &ListState {
        &self.list
    }

    /// Where the reader is: `None` when following the tail.
    pub fn anchor(&self) -> Option<Anchor> {
        if self.list.is_following_tail() {
            return None;
        }
        let top = self.list.logical_scroll_top();
        self.items.key(top.item_ix).map(|key| Anchor {
            key,
            offset: top.offset_in_item,
        })
    }

    /// Measures every row again where it stands (names, roles or channels
    /// that rows resolve changed), keeping the reader in place.
    pub fn remeasure_all(&mut self, cx: &mut Context<Self>) {
        let count = self.list.item_count();
        self.list.remeasure_items(0..count);
        cx.notify();
    }

    /// Measures the row of `key` again (its height changed in place, as
    /// when the edit field opens or grows).
    pub fn remeasure_key(&mut self, key: MessageKey, cx: &mut Context<Self>) {
        if let Some(ix) = self.items.position(key) {
            self.list.remeasure_items(ix..ix + 1);
            cx.notify();
        }
    }

    /// Scrolls the row of `key` into view (an edit opened from the
    /// keyboard on a row above the fold).
    pub fn reveal_key(&mut self, key: MessageKey, cx: &mut Context<Self>) {
        if let Some(ix) = self.items.position(key) {
            self.to_end = false;
            // Following the tail would pull the list back down.
            self.list.pause_following_tail();
            self.list.scroll_to_reveal_item(ix);
            cx.notify();
        }
    }

    /// Holds the row that has the focus (a message being edited): the list
    /// goes on drawing it out of view, so it keeps the focus.
    pub fn hold_row(&mut self, row: Option<(MessageKey, FocusHandle)>, cx: &mut Context<Self>) {
        // The list draws the first row its focus is tied to.
        if let Some((key, _)) = self.held.take() {
            self.tie_focus(key, None);
        }
        self.held = row;
        self.keep_held();
        cx.notify();
    }

    /// Ties the focus to the held row's item: a splice or reset loses it.
    fn keep_held(&self) {
        if let Some((key, focus)) = &self.held {
            self.tie_focus(*key, Some(focus.clone()));
        }
    }

    fn tie_focus(&self, key: MessageKey, focus: Option<FocusHandle>) {
        let Some(ix) = self.items.position(key) else {
            return;
        };
        let top = self.list.logical_scroll_top();
        self.list.splice_focusable(ix..ix + 1, [focus]);
        if !self.list.is_following_tail() && top.item_ix == ix {
            self.list.scroll_to(top);
        }
    }

    /// The bottom padding the list itself draws. With a row held it moves
    /// around the list: GPUI lays that row out right after the last one in
    /// view, and it would show through the padding.
    fn list_padding(&self) -> Pixels {
        match self.held {
            Some(_) => px(0.),
            None => self.bottom_padding,
        }
    }

    /// Whether the reader is at the live edge.
    pub fn at_bottom(&self) -> bool {
        self.at_bottom
    }

    /// Whether the reader is well above the end of the held rows.
    pub fn away(&self) -> bool {
        self.away
    }

    /// Puts the row of `key` at the top (the NEW line a visit opens at).
    /// When all that follows it fits, the next layout is at the end again.
    pub fn open_at(&mut self, key: MessageKey, cx: &mut Context<Self>) {
        self.return_to(
            Anchor {
                key,
                offset: px(0.),
            },
            cx,
        );
    }

    /// Goes back to where a reader left the conversation, or to the nearest
    /// newer row when that one is not held any more. Returns `false`, moving
    /// nothing, when nothing that new is held.
    pub fn return_to(&mut self, anchor: Anchor, cx: &mut Context<Self>) -> bool {
        // The NEW line set just before this may cut a run in two.
        self.apply_changes(cx);
        let Some((item_ix, offset_in_item)) = self.place_of(anchor) else {
            return false;
        };
        self.to_end = false;
        self.list.scroll_to(ListOffset {
            item_ix,
            offset_in_item,
        });
        let view = self.viewport();
        self.check_edges(view, None, cx);
        cx.notify();
        true
    }

    /// Goes to the newest messages: the end of the held rows, and of the
    /// page that replaces them when the list is deep in history.
    pub fn scroll_to_end(&mut self, cx: &mut Context<Self>) {
        self.to_end = true;
        self.follow_end(cx);
    }

    /// Scrolls to the end of the held rows, and follows it where that is
    /// the live edge.
    fn follow_end(&mut self, cx: &mut Context<Self>) {
        self.list.set_follow_mode(if self.attached {
            gpui::FollowMode::Tail
        } else {
            gpui::FollowMode::Normal
        });
        self.list.scroll_to_end();
        cx.notify();
    }

    /// Ties the view to a row. Deep in history a list at the end of its
    /// rows would otherwise stay at the end as pages arrive below, and so
    /// ask for the next one, up to the present.
    fn hold_still(&self) {
        self.list.set_follow_mode(gpui::FollowMode::Normal);
        // Tied to a row already. After a reset no row is measured, so the
        // heights below would say "at the end" for any row.
        if self.list.logical_scroll_top().item_ix < self.list.item_count() {
            return;
        }
        let end = self.list.max_offset_for_scrollbar().y + self.list_padding();
        let top = -self.list.scroll_px_offset_for_scrollbar().y;
        // Short of the very end by enough to be neither "stick to the
        // bottom" nor a drag to the end.
        let hold = end - px(2.);
        if top >= hold {
            self.list
                .set_offset_from_scrollbar(point(px(0.), -hold.max(px(0.))));
        }
    }

    /// Scrolls one page towards older or newer rows: [`PAGE_FRACTION`] of
    /// the visible height, so the last lines read stay in view. Always less
    /// than [`OVERDRAW`], as rows further out may not be measured yet: the
    /// list would jump over them, or take their edge for the live edge.
    pub fn scroll_page(&mut self, towards: Page, cx: &mut Context<Self>) {
        let height = self.list.viewport_bounds().size.height;
        let page = (height * PAGE_FRACTION).min(OVERDRAW * PAGE_FRACTION);
        let following = self.list.is_following_tail();
        if page <= px(0.) || (following && towards == Page::Newer) {
            return;
        }
        self.to_end = false;
        let end = self.list.max_offset_for_scrollbar().y + self.list_padding();
        let top = if following {
            // The list names the end of its rows as its top here (G-632).
            end
        } else {
            -self.list.scroll_px_offset_for_scrollbar().y
        };
        match towards {
            Page::Newer if top + page >= end => self.follow_end(cx),
            Page::Newer => self.list.scroll_by(page),
            Page::Older => self
                .list
                .set_offset_from_scrollbar(point(px(0.), (page - top).min(px(0.)))),
        }
        self.check_edges(self.viewport(), None, cx);
        self.turn_page(towards, cx);
        cx.notify();
    }

    fn apply_changes(&mut self, cx: &mut Context<Self>) {
        // The anchor as it was before this batch, by message: a reset loses
        // ListState's own.
        let before = self.anchor();
        let changes = self.window.update(cx, |w, _| w.take_changes());
        let old = (!changes.is_empty()).then(|| {
            let now = Items::of(self.window.read(cx));
            std::mem::replace(&mut self.items, now)
        });
        let changes = match &old {
            Some(old) => self.items.changes(old, changes),
            None => changes,
        };
        let attached = self.window.read(cx).newer() == HistoryEdge::End;
        let was_attached = std::mem::replace(&mut self.attached, attached);
        if !was_attached && !changes.is_empty() {
            self.hold_still();
        }
        let mut reset = false;
        // The held row's item, followed through the splices; lost when one
        // replaces it.
        let mut held_at = self.held_at(old.as_ref());
        let mut held_lost = false;
        let mut pages = false;
        for change in changes {
            match change {
                ListChange::Splice { range, count } => {
                    if let Some(ix) = held_at.as_mut() {
                        if range.contains(ix) {
                            held_lost = true;
                        } else if range.end <= *ix {
                            *ix = *ix - range.len() + count;
                        }
                    }
                    self.list.splice(range, count);
                    pages |= count >= PAGE_ROWS;
                }
                ListChange::Changed { range } => self.list.remeasure_items(range),
                ListChange::Reset { count } => {
                    self.list.reset_with_uniform_height(count, USUAL_ROW);
                    reset = true;
                }
            }
        }
        if pages {
            drop(self.list.clone().with_uniform_item_height(USUAL_ROW));
        }
        if reset {
            self.restore(before.filter(|_| !self.to_end));
        } else if let (Some(before), Some(old)) = (before, &old) {
            self.keep_line(before, old);
        }
        self.check_held(reset || held_lost || held_at.is_none(), cx);
        if !attached {
            self.list.set_follow_mode(gpui::FollowMode::Normal);
        } else if !was_attached {
            // The newest were asked for and are here: follow them.
            let at = self.list.logical_scroll_top();
            self.list.set_follow_mode(gpui::FollowMode::Tail);
            if self.to_end {
                self.list.scroll_to_end();
            } else {
                self.list.scroll_to(at);
            }
        }
        // The newest are here.
        self.to_end &= !attached;
        if let Some(jump) = self.window.update(cx, |w, _| w.take_jump()) {
            self.to_end = false;
            let key = MessageKey::Server(jump.message);
            let at = self.items.position(key);
            if let (true, Some(ix)) = (jump.landing == JumpLanding::Found, at) {
                self.list.scroll_to(ListOffset {
                    item_ix: ix.saturating_sub(JUMP_CONTEXT_ROWS),
                    offset_in_item: px(0.),
                });
            }
            cx.emit(MessageListEvent::Jumped {
                message: jump.message,
                // Found, but deleted before the list drew it.
                landing: match jump.landing {
                    JumpLanding::Found if at.is_none() => JumpLanding::Gone,
                    landing => landing,
                },
            });
        }
        let view = self.viewport();
        self.check_edges(view, None, cx);
        cx.notify();
    }

    /// Where the held row was before the changes (`old` is `None` when
    /// there are none).
    fn held_at(&self, old: Option<&Items>) -> Option<usize> {
        let (key, _) = self.held.as_ref()?;
        old.unwrap_or(&self.items).position(*key)
    }

    fn check_held(&mut self, lost: bool, cx: &mut Context<Self>) {
        let Some((key, _)) = &self.held else {
            return;
        };
        // A folded one counts: its line stands for it.
        if self.items.containing(*key).is_some() {
            if lost {
                self.keep_held();
            }
            return;
        }
        let deleted = match key {
            MessageKey::Server(id) => self.window.read(cx).was_deleted(*id),
            _ => false,
        };
        // An empty window is being loaded again: the row may come back.
        if deleted || !self.items.is_empty() {
            self.held = None;
            cx.emit(MessageListEvent::HeldRowGone { deleted });
        }
    }

    /// Where the list stands for `anchor`: its row, else the line it is
    /// folded under, else the nearest newer.
    fn place_of(&self, anchor: Anchor) -> Option<(usize, Pixels)> {
        let at = self.items.position(anchor.key);
        at.map(|ix| (ix, anchor.offset)).or_else(|| {
            let line = self.items.containing(anchor.key);
            let near = line.or_else(|| self.items.keys().position(|k| k > anchor.key));
            near.map(|ix| (ix, px(0.)))
        })
    }

    /// After a reset: back to the anchored message, or the nearest newer
    /// one when it is gone; to the live edge when there was no anchor or
    /// nothing newer is held.
    fn restore(&mut self, anchor: Option<Anchor>) {
        match anchor.and_then(|a| self.place_of(a)) {
            // `scroll_to` pauses following and keeps Tail mode, so reaching
            // the bottom again resumes it.
            Some((item_ix, offset_in_item)) => {
                self.list.scroll_to(ListOffset {
                    item_ix,
                    offset_in_item,
                });
            }
            None => {
                self.list.set_follow_mode(gpui::FollowMode::Tail);
                self.list.scroll_to_end();
            }
        }
    }

    /// The viewport as the list state has it (outside the scroll handler).
    fn viewport(&self) -> Viewport {
        let near = self.items.row_count().saturating_sub(PAGE_AHEAD_ROWS);
        Viewport {
            top: self.items.row(self.list.logical_scroll_top().item_ix),
            near_end: self.list.item_is_below_viewport(self.items.holding(near)) == Some(false),
            following: self.list.is_following_tail(),
            torn: self.torn(|| self.rows_in_view()),
        }
    }

    /// Reports what the finished layout shows: the live edge (a list whose
    /// rows below the reader all fit follows it again without a scroll),
    /// the newest message in view, and how far the end is.
    fn after_layout(&mut self, cx: &mut Context<Self>) {
        self.follow_bar(cx);
        let following = self.list.is_following_tail();
        self.check_bottom(following, cx);
        let last = self.items.len().checked_sub(1);
        let away = !following
            && last.is_some_and(|last| match self.list.bounds_for_item(last) {
                Some(b) => b.bottom() - self.list.viewport_bounds().bottom() > AWAY,
                None => true,
            });
        if away != self.away {
            self.away = away;
            cx.emit(MessageListEvent::Away(away));
        }
        if self.at_bottom {
            return;
        }
        let seen = self
            .in_view()
            .filter_map(|item| match self.items.newest_of(item)? {
                MessageKey::Server(id) => Some(id),
                MessageKey::Local(_) => None,
            })
            .last();
        if let Some(id) = seen.filter(|_| seen > self.seen) {
            self.seen = seen;
            cx.emit(MessageListEvent::Seen(id));
        }
    }

    /// The items from the first in view to the last, while the reader is above
    /// the live edge (following it, the list names its end as its top).
    fn in_view(&self) -> impl Iterator<Item = usize> {
        (self.list.logical_scroll_top().item_ix..self.items.len())
            .take_while(|ix| self.list.item_is_below_viewport(*ix) == Some(false))
    }

    /// The newest message the reader sees; of folded ones the first, which
    /// has their line.
    pub fn newest_in_view(&self) -> Option<MessageKey> {
        let last = if self.at_bottom {
            self.items.len().checked_sub(1)
        } else {
            self.in_view().last()
        };
        self.items.key(last?)
    }

    fn check_bottom(&mut self, following: bool, cx: &mut Context<Self>) {
        let at_bottom = following && self.window.read(cx).newer() == HistoryEdge::End;
        if at_bottom != self.at_bottom {
            self.at_bottom = at_bottom;
            cx.emit(MessageListEvent::AtBottom(at_bottom));
            if at_bottom {
                cx.emit(MessageListEvent::AtLiveEdge);
            }
        }
    }

    /// Asks for pages near either end, and reports the live edge. `towards`:
    /// where the reader goes.
    fn check_edges(&mut self, view: Viewport, towards: Option<Page>, cx: &mut Context<Self>) {
        let w = self.window.read(cx);
        let (older, newer) = (w.older(), w.newer());
        self.check_bottom(view.following, cx);
        if self.items.is_empty() {
            return;
        }
        let now = Instant::now();
        let asks = |page, near| near && (!view.torn || towards == Some(page));
        let older = asks(Page::Older, view.top < PAGE_AHEAD_ROWS).then_some(older);
        let newer = asks(Page::Newer, view.near_end).then_some(newer);
        if older.is_some_and(|end| may_ask(end, &mut self.retried.0, now)) {
            cx.emit(MessageListEvent::NeedOlder);
        }
        if newer.is_some_and(|end| may_ask(end, &mut self.retried.1, now)) {
            cx.emit(MessageListEvent::NeedNewer);
        }
    }
}

/// What the edge checks need of the viewport.
#[derive(Debug, Clone, Copy)]
struct Viewport {
    /// The first visible row.
    top: usize,
    /// The newest rows are within [`PAGE_AHEAD_ROWS`] of the viewport.
    near_end: bool,
    /// Following the tail.
    following: bool,
    /// Only the end the reader goes towards may ask for a page.
    torn: bool,
}

/// Whether an end may be asked for now: `More` always (the client ignores
/// repeats while a page loads), `Failed` once per [`RETRY_FAILED_AFTER`].
fn may_ask(edge: HistoryEdge, last: &mut Option<Instant>, now: Instant) -> bool {
    match edge {
        HistoryEdge::More => {
            *last = None;
            true
        }
        HistoryEdge::Failed => {
            let due = last.is_none_or(|t| now.saturating_duration_since(t) >= RETRY_FAILED_AFTER);
            if due {
                *last = Some(now);
            }
            due
        }
        HistoryEdge::Loading | HistoryEdge::End => false,
    }
}

impl Render for MessageList {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.draws += 1;
        // The list's own item count is the one that matters: between a
        // window change and its batch the window may already hold rows.
        let state = if self.items.is_empty() {
            empty_state(self.window.read(cx))
        } else {
            None
        };
        match state {
            Some(EmptyState::Loading) => {
                return div()
                    .size_full()
                    .pb(self.bottom_padding)
                    .child(crate::components::MessageSkeleton)
                    .into_any_element();
            }
            Some(EmptyState::Failed) => {
                return div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(12.))
                    .children(failed_note(&MessageListEvent::NeedOlder, cx))
                    .into_any_element();
            }
            Some(EmptyState::Start) => {
                let start = self
                    .render_start
                    .as_ref()
                    .map(|r| r(window, cx))
                    .unwrap_or_else(|| div().into_any_element());
                return div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .justify_end()
                    .pb(self.bottom_padding)
                    .child(start)
                    .into_any_element();
            }
            None => {}
        }
        let render_row = Rc::clone(&self.render_row);
        let source = self.window.clone();
        let this = cx.entity().downgrade();
        let width = canvas(
            move |bounds, _, cx| {
                this.update(cx, |l, cx| l.laid_out(bounds.size.width, cx))
                    .ok();
            },
            |_, (), _, _| {},
        )
        .absolute()
        .size_full();
        // Laid out after the list, so it reads this frame's positions.
        let laid_out = {
            let this = cx.entity().downgrade();
            canvas(
                move |_, _, cx| {
                    this.update(cx, |l, cx| l.after_layout(cx)).ok();
                },
                |_, (), _, _| {},
            )
            .absolute()
            .size_0()
        };
        let at = self.items.rows();
        let rows = list(self.list.clone(), move |item, window, cx| {
            let row = |ix: usize| Some((ix, source.read(cx).rows().get(ix)?.clone()));
            match at.get(item).copied().and_then(row) {
                Some((ix, r)) => render_row(&r, ix, window, cx),
                None => gpui::div().into_any_element(),
            }
        })
        .size_full()
        .pb(self.list_padding());
        div()
            .relative()
            .size_full()
            .on_scroll(cx.listener(Self::wheel))
            .pb(self.bottom_padding - self.list_padding())
            .child(width)
            .child(rows)
            .child(laid_out)
            .child(self.scroll_bar())
            .children(self.end_notes(cx))
            .into_any_element()
    }
}

impl MessageList {
    /// Whether the reader is within [`NEAR_OLDEST`] of the oldest held row.
    /// In pixels: a list that follows its tail names the end as its top row,
    /// even when all its rows are in view. Rows not laid out yet count as
    /// nothing, but then the [`OVERDRAW`] below them does.
    fn near_oldest(&self) -> bool {
        -self.list.scroll_px_offset_for_scrollbar().y < NEAR_OLDEST
    }

    /// What is said over the rows about the pages at either end, while the
    /// reader is near that end.
    fn end_notes(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let (older, newer) = {
            let w = self.window.read(cx);
            (w.older(), w.newer())
        };
        if !matches!(older, HistoryEdge::Loading | HistoryEdge::Failed)
            && newer != HistoryEdge::Failed
        {
            return Vec::new();
        }
        let mut out = Vec::new();
        if older == HistoryEdge::Loading && self.near_oldest() {
            let color = Theme::of(cx).colors.text_muted;
            out.push(
                div()
                    .debug_selector(|| "messages-older-loading".into())
                    .absolute()
                    .top(px(8.))
                    .left_0()
                    .right_0()
                    .flex()
                    .justify_center()
                    .text_color(color)
                    .child(spinner())
                    .into_any_element(),
            );
        }
        if older == HistoryEdge::Failed && self.near_oldest() {
            let note = failed_banner("messages-older-failed", MessageListEvent::NeedOlder, cx);
            out.push(note.top(px(8.)).into_any_element());
        }
        if newer == HistoryEdge::Failed && self.viewport().near_end {
            let note = failed_banner("messages-newer-failed", MessageListEvent::NeedNewer, cx);
            // Above the owner's "Jump to present".
            out.push(note.bottom(px(52.)).into_any_element());
        }
        out
    }
}

/// "Couldn't load messages." and its Retry, which asks the owner for `again`.
fn failed_note(again: &MessageListEvent, cx: &mut Context<MessageList>) -> [AnyElement; 2] {
    let t = Theme::of(cx);
    let c = t.colors;
    let again = *again;
    [
        div()
            .text_size(t.text.sm)
            .text_color(c.text_muted)
            .child(Text::new(Key::MessagesLoadFailed).resolve())
            .into_any_element(),
        crate::pressable(div().id("messages-retry"), cx)
            .debug_selector(|| "messages-retry".into())
            .px(px(16.))
            .py(px(4.))
            .rounded(t.radius.sm)
            .border_1()
            .border_color(c.text_muted)
            .text_size(t.text.sm)
            .text_color(c.text_muted)
            .cursor_pointer()
            .hover(move |s| s.bg(c.bg_hover).text_color(c.text_normal))
            .child(Text::new(Key::MessagesRetry).resolve())
            .on_click(cx.listener(move |_, _, _, cx| cx.emit(again)))
            .into_any_element(),
    ]
}

/// The note as a small banner in the middle of an end of the list; the
/// caller says which end.
fn failed_banner(
    name: &'static str,
    again: MessageListEvent,
    cx: &mut Context<MessageList>,
) -> Div {
    let [text, retry] = failed_note(&again, cx);
    let t = Theme::of(cx);
    div()
        .absolute()
        .left_0()
        .right_0()
        .flex()
        .justify_center()
        .child(
            div()
                .debug_selector(move || name.into())
                .flex()
                .items_center()
                .gap(px(12.))
                .px(px(12.))
                .py(px(6.))
                .rounded(t.radius.md)
                .bg(t.colors.bg_secondary)
                .shadow_md()
                .occlude()
                .child(text)
                .child(retry),
        )
}
