//! The forum view: which forum it shows, how far its list was read, and the
//! pieces under each other.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    App, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Render,
    Styled as _, Subscription, Task, WeakEntity, Window, canvas, div, prelude::FluentBuilder as _,
    px,
};
use owncord_client::types::{
    ChannelId, ChannelRow, ForumBoard, ForumSort, SessionId, TagId, UserId,
};
use owncord_ui::{ListFocus, OverlayHost, Theme, VirtualRows};
use owncord_viewmodel::{
    ForumFoot, ForumLayout, ForumPages, ForumPosts, Lost, MainContent, ShownAgain, ViewModels,
};

use crate::ForumActions;
use crate::names::Names;
use crate::new_post::NewPostDialog;
use crate::post::author;
use crate::rows::{self, RowKey, Shape};

/// How often "4 minutes ago" is written again.
const TICK: Duration = Duration::from_secs(30);

/// The forum in the main pane.
pub struct ForumView {
    pub(crate) models: Entity<ViewModels>,
    pub(crate) actions: Rc<dyn ForumActions>,
    overlay: WeakEntity<OverlayHost>,
    new_post: Option<WeakEntity<NewPostDialog>>,
    /// The forum shown; `None` while the main pane shows something else.
    pub(crate) place: Option<(SessionId, ChannelId)>,
    pub(crate) pages: ForumPages,
    /// The blocked people whose posts show all the same.
    shown_again: ShownAgain,
    /// The page on its way. Dropping it drops the page.
    read: Task<()>,
    offline: bool,
    pub(crate) names: Rc<Names>,
    names_made: u32,
    rows: Rc<VirtualRows<RowKey>>,
    pub(crate) keyboard: ListFocus<ChannelId>,
    width: Rc<Cell<Pixels>>,
    _tick: Task<()>,
    _subscriptions: Vec<Subscription>,
}

impl std::fmt::Debug for ForumView {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ForumView")
            .field("place", &self.place)
            .finish_non_exhaustive()
    }
}

impl ForumView {
    /// The view over `models`; it reads through `actions` and shows New Post
    /// on `overlay`.
    pub fn new(
        models: Entity<ViewModels>,
        actions: Rc<dyn ForumActions>,
        overlay: WeakEntity<OverlayHost>,
        cx: &mut Context<Self>,
    ) -> Self {
        let m = models.read(cx);
        let (navigator, tree) = (m.navigator.clone(), m.shown_tree().clone());
        let (servers, members) = (m.servers.clone(), m.shown_members().clone());
        let (threads, activity) = (m.threads.clone(), m.activity.clone());
        let (choices, blocks) = (m.forum_choices.clone(), m.blocks.clone());
        let subscriptions = vec![
            cx.observe(&navigator, |v, _, cx| v.sync(cx)),
            cx.observe(&tree, |v, _, cx| v.sync(cx)),
            cx.observe(&servers, |v, _, cx| v.sync(cx)),
            cx.observe(&members, |v, _, cx| v.sync_names(cx)),
            cx.observe(&threads, |v, _, cx| v.redraw(cx)),
            cx.observe(&activity, |v, _, cx| v.redraw(cx)),
            cx.observe(&choices, |v, _, cx| v.redraw(cx)),
            cx.observe(&blocks, |v, blocks, cx| {
                if let Some((session, _)) = v.place {
                    v.shown_again.follow(blocks.read(cx), session);
                }
                v.redraw(cx);
            }),
        ];
        let tick = cx.spawn(async move |this: WeakEntity<Self>, cx| {
            loop {
                cx.background_executor().timer(TICK).await;
                if this.update(cx, |v, cx| v.redraw(cx)).is_err() {
                    return;
                }
            }
        });
        let mut view = Self {
            names: Rc::default(),
            names_made: 0,
            models,
            actions,
            overlay,
            new_post: None,
            place: None,
            pages: ForumPages::new(),
            shown_again: ShownAgain::default(),
            read: Task::ready(()),
            offline: false,
            rows: Rc::new(VirtualRows::new()),
            keyboard: ListFocus::new(cx),
            width: Rc::new(Cell::new(px(0.))),
            _tick: tick,
            _subscriptions: subscriptions,
        };
        view.sync(cx);
        view
    }

    fn redraw(&self, cx: &mut Context<Self>) {
        if self.place.is_some() {
            cx.notify();
        }
    }

    /// Looks the names up again when one may be another. The view is kept
    /// while no forum shows, and who is present comes several times a second.
    fn sync_names(&mut self, cx: &mut Context<Self>) {
        let m = self.models.read(cx);
        if self.place.is_none() || self.names.rev == m.shown_members().read(cx).rows_rev() {
            return;
        }
        self.names = Rc::new(Names::of(m, cx));
        self.names_made += 1;
        cx.notify();
    }

    /// Times the names were looked up (tests).
    pub fn names_made(&self) -> u32 {
        self.names_made
    }

    /// Follows the navigator, the forum's tags and the connection.
    fn sync(&mut self, cx: &mut Context<Self>) {
        let m = self.models.read(cx);
        let nav = m.navigator.read(cx);
        let place = (nav.session().zip(nav.main_channel()))
            .filter(|_| m.main_content(cx) == Some(MainContent::Forum));
        let offline = place.is_some_and(|(session, _)| {
            let servers = m.servers.read(cx).entries();
            let entry = servers.iter().find(|e| e.session == Some(session));
            entry.and_then(|e| e.lost).is_some_and(Lost::is_offline)
        });
        let back = std::mem::replace(&mut self.offline, offline) && !offline;
        if let Some(d) = self.new_post() {
            // Another place took over, maybe by a click on a notification:
            // the window stays while there is something to lose.
            let left = place != self.place;
            d.update(cx, |d, cx| {
                if d.is_orphan(cx) || (left && !d.is_in_use(cx)) {
                    d.close(cx);
                }
            });
        }
        if place != self.place {
            self.place = place;
            self.sync_names(cx);
            self.pages = ForumPages::new();
            self.shown_again = ShownAgain::default();
            self.rows = Rc::new(VirtualRows::new());
            self.read = Task::ready(());
            self.load(cx);
            cx.notify();
            return;
        }
        if place.is_none() {
            return;
        }
        let board = self.board(cx);
        let kept = |tag| board.as_ref().is_some_and(|b| b.tag(tag).is_some());
        if self.pages.retain_tags(kept) {
            self.load(cx);
        } else if back {
            // Changes were missed.
            self.pages.refresh();
            self.load(cx);
        }
        cx.notify();
    }

    /// The forum's channel.
    pub(crate) fn channel(&self, cx: &App) -> Option<Arc<ChannelRow>> {
        let (_, forum) = self.place?;
        let tree = self.models.read(cx).shown_tree().read(cx);
        tree.channel(forum).cloned()
    }

    pub(crate) fn board(&self, cx: &App) -> Option<Arc<ForumBoard>> {
        self.channel(cx)?.forum.clone()
    }

    /// Reads the next page, unless one is on its way or the last one failed.
    pub(crate) fn load(&mut self, cx: &mut Context<Self>) {
        let query = self.pages.start();
        self.ask(query, cx);
    }

    /// Reads the page that failed again.
    pub(crate) fn retry(&mut self, cx: &mut Context<Self>) {
        let query = self.pages.retry();
        self.ask(query, cx);
    }

    fn ask(&mut self, query: Option<owncord_client::types::ThreadQuery>, cx: &mut Context<Self>) {
        let Some(((session, forum), query)) = self.place.zip(query) else {
            return;
        };
        let page = self.actions.load_posts(session, forum, query, cx);
        // The view owns the read, so a page never lands in another list.
        self.read = cx.spawn(async move |this, cx| {
            let page = page.await;
            this.update(cx, |v, cx| {
                if v.pages.land(page.as_ref()) {
                    v.load(cx);
                }
                cx.notify();
            })
            .ok();
        });
        cx.notify();
    }

    pub(crate) fn set_sort(&mut self, sort: ForumSort, cx: &mut Context<Self>) {
        if self.pages.set_sort(sort) {
            self.start_over(cx);
        }
    }

    pub(crate) fn toggle_tag(&mut self, tag: TagId, cx: &mut Context<Self>) {
        if self.pages.toggle_tag(tag) {
            self.start_over(cx);
        }
    }

    pub(crate) fn clear_tags(&mut self, cx: &mut Context<Self>) {
        if self.pages.retain_tags(|_| false) {
            self.start_over(cx);
        }
    }

    fn start_over(&mut self, cx: &mut Context<Self>) {
        self.rows = Rc::new(VirtualRows::new());
        self.load(cx);
        cx.notify();
    }

    /// Opens `post` in the shell's thread column.
    pub(crate) fn open_post(&self, post: ChannelId, cx: &mut App) {
        let navigator = self.models.read(cx).navigator.clone();
        navigator.update(cx, |n, cx| {
            if n.open_thread(post) {
                cx.notify();
            }
        });
    }

    /// Whether the user may write a post here; the server decides in the end.
    pub(crate) fn may_post(&self, cx: &App) -> bool {
        self.channel(cx).is_some_and(|c| c.can_send != Some(false))
    }

    /// The New Post window, while it is open.
    pub fn new_post(&self) -> Option<Entity<NewPostDialog>> {
        self.new_post.as_ref()?.upgrade()
    }

    /// Opens New Post over the shell.
    pub(crate) fn write_post(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(place), Some(host)) = (self.place, self.overlay.upgrade()) else {
            return;
        };
        if self.new_post().is_none() {
            let me = cx.entity().downgrade();
            let dialog = NewPostDialog::open(self, me, place, &host, window, cx);
            self.new_post = Some(dialog.downgrade());
        }
    }

    /// The posts shown, and how many of blocked people are left out.
    fn posts(&self, cx: &App) -> (ForumPosts, usize) {
        let Some((session, forum)) = self.place else {
            return (ForumPosts::default(), 0);
        };
        let threads = self.models.read(cx).threads.read(cx);
        let mut posts = self.pages.posts(forum, threads.all(session));
        let without = self.without(cx);
        let mut left_out = 0;
        for half in [&mut posts.open, &mut posts.archived] {
            let all = half.len();
            half.retain(|t| !author(t).is_some_and(|by| without.contains(&by)));
            left_out += all - half.len();
        }
        (posts, left_out)
    }

    /// The people whose words are left out.
    pub(crate) fn without(&self, cx: &App) -> Vec<UserId> {
        let blocks = self.models.read(cx).blocks.read(cx);
        (self.place).map_or_else(Vec::new, |(session, _)| {
            self.shown_again.left_out(blocks, session)
        })
    }

    /// Shows the posts of blocked people too.
    pub(crate) fn show_blocked(&mut self, cx: &mut Context<Self>) {
        let blocks = self.models.read(cx).blocks.clone();
        if let Some((session, _)) = self.place {
            self.shown_again.show(blocks.read(cx), session);
            cx.notify();
        }
    }
}

impl Render for ForumView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *Theme::of(cx);
        let choices = *self.models.read(cx).forum_choices.read(cx);
        let width = self.width.get();
        let shape = Shape::of(choices.layout, width);
        let (posts, left_out) = self.posts(cx);
        let posts = Rc::new(posts);
        let foot = self.pages.foot();
        let keys = rows::keys(&posts, left_out, shape, foot);
        let none = posts.open.is_empty() && posts.archived.is_empty();
        let columns = shape == Shape::Table && !none;
        let empty = foot == ForumFoot::End && none && left_out == 0;
        self.rows.sync(keys.clone());
        (self.keyboard).begin(&rows::stops(&keys), &self.rows.list(), window, cx);
        let (seen, me) = (Rc::clone(&self.width), cx.entity().downgrade());
        div()
            .id("forum")
            .debug_selector(|| "forum".into())
            .size_full()
            .min_h_0()
            .flex()
            .flex_col()
            .child(
                // Tells the width, which decides what a row holds.
                canvas(
                    move |bounds, _, cx| {
                        let width = bounds.size.width;
                        if seen.replace(width) != width {
                            let me = me.clone();
                            cx.defer(move |cx| drop(me.update(cx, |_, cx| cx.notify())));
                        }
                    },
                    |_, (), _, _| {},
                )
                .w_full()
                .h(px(0.)),
            )
            .child(self.bar(choices, width, cx))
            .children(self.guidelines(choices, cx))
            .when(columns, |d| d.child(rows::columns(cx)))
            .child(if empty {
                rows::empty(!self.pages.tags().is_empty(), self.may_post(cx), cx)
            } else {
                self.keyboard
                    .area(div().id("forum-posts"))
                    .flex_1()
                    .min_h_0()
                    .when(choices.layout != ForumLayout::Reader, |d| d.px(t.space.s3))
                    .child(self.list(self.rows.list(), Rc::new(keys), posts, shape, cx))
                    .into_any_element()
            })
    }
}
