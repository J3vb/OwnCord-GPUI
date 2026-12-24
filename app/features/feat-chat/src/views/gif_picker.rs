//! The GIFs of the popup (UI-124): a search, what is popular now while it is
//! empty, and the user's saved GIFs. The user's own server asks the provider;
//! the pictures come from the provider's site, so nothing loads, and no
//! query leaves, before the user consents. Rules as the current client's
//! (J3vb/OwnCord `Client/src/features/messaging/GifPicker.ts` and
//! `Client/src/lib/media/gifPager.ts`).

use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, Context, ElementId, Entity, FocusHandle,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, ScrollStrategy, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Task, UniformListScrollHandle,
    WeakEntity, Window, div, px, uniform_list,
};
use owncord_client::gifs::{Gif, GifError, GifPage};
use owncord_client::types::SessionId;
use owncord_services::GifDesk;
use owncord_services::gifs::PICKER_ITEM;
use owncord_ui::kit::{IconName, icon, tooltip};
use owncord_ui::scroll_bar::{Bar, barred_list};
use owncord_ui::{
    Button, ButtonKind, FieldEvent, Key, Text, TextField, Theme, over_picture, pressable,
};

use super::external;
use super::gif_thumb::{may_load, thumb};
use super::picker_grid::{GridRow, GridRows};
use super::shell::ServerShell;

const COLUMNS: usize = 2;
/// A cell's size, and the room between two.
const CELL: (f32, f32) = (155., 110.);
const GAP: f32 = 6.;
/// How long the search waits for more typing.
const SEARCH_DELAY: Duration = Duration::from_millis(300);
/// How long a next page that failed is left alone.
const RETRY_AFTER: Duration = Duration::from_secs(3);
/// Rows left below the screen when the next page is asked for.
const ROWS_AHEAD: usize = 4;
/// Most pages of one search.
const MAX_PAGES: usize = 10;

/// Takes the GIF that was picked.
pub(super) type OnPick = Rc<dyn Fn(Gif, &mut Window, &mut App)>;

/// How the first page of the search stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Load {
    Reading,
    Ready,
    Failed,
    /// The server offers no GIFs.
    Disabled,
}

/// The GIF tab.
pub struct GifPicker {
    shell: WeakEntity<ServerShell>,
    session: SessionId,
    /// The server, as the consent for other sites knows it.
    key: Arc<str>,
    on_pick: OnPick,
    search: TextField,
    /// The saved GIFs have no search field, so the grid takes the keys.
    grid_focus: FocusHandle,
    favorites: bool,
    /// The search the GIFs are of.
    query: String,
    gifs: Vec<Gif>,
    next: Option<String>,
    pages: usize,
    load: Load,
    /// The next page failed; scrolling asks again after [`RETRY_AFTER`].
    stalled: bool,
    /// The cell the arrow keys are on.
    active: Option<usize>,
    scroll: UniformListScrollHandle,
    typing: Option<Task<()>>,
    reading: Option<Task<()>>,
    _subs: Vec<Subscription>,
}

impl GifPicker {
    pub(super) fn new(
        shell: WeakEntity<ServerShell>,
        session: SessionId,
        key: Arc<str>,
        on_pick: OnPick,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<Self> {
        let search = TextField::new(Text::new(Key::GifSearch), false, window, cx);
        cx.new(|cx| {
            let mut subs = vec![
                search.subscribe(window, cx, |this: &mut Self, ev, window, cx| match ev {
                    FieldEvent::Changed => this.search_later(cx),
                    FieldEvent::Submit => this.submit(window, cx),
                }),
            ];
            if let Some(tick) = owncord_services::Pictures::tick(cx) {
                subs.push(cx.observe(&tick, |_, _, cx| cx.notify()));
            }
            if let Some(desk) = GifDesk::get(cx) {
                subs.push(cx.observe(&desk.saved, |this, saved, cx| {
                    if this.favorites && !saved.read(cx).supported(this.session) {
                        this.show_favorites(false, cx);
                    }
                    cx.notify();
                }));
            }
            let mut picker = Self {
                shell,
                session,
                key,
                on_pick,
                search,
                grid_focus: cx.focus_handle().tab_stop(true),
                favorites: false,
                query: String::new(),
                gifs: Vec::new(),
                next: None,
                pages: 0,
                load: Load::Reading,
                stalled: false,
                active: None,
                scroll: UniformListScrollHandle::new(),
                typing: None,
                reading: None,
                _subs: subs,
            };
            picker.read(cx);
            picker
        })
    }

    /// Puts the keys where they are used: the search, or the saved GIFs.
    pub(super) fn focus(&self, window: &mut Window, cx: &mut App) {
        if self.favorites {
            window.focus(&self.grid_focus, cx);
        } else {
            self.search.focus(window, cx);
        }
    }

    /// The GIFs on show.
    fn cells(&self, cx: &App) -> Vec<Gif> {
        if !self.favorites {
            return self.gifs.clone();
        }
        GifDesk::get(cx).map_or_else(Vec::new, |d| d.saved.read(cx).list(self.session).to_vec())
    }

    /// The titles of the GIFs shown, in order (tests).
    pub fn shown(&self, cx: &App) -> Vec<String> {
        self.cells(cx).iter().map(|g| g.title.to_string()).collect()
    }

    /// Where the search is typed (tests).
    pub fn search(&self) -> &TextField {
        &self.search
    }

    fn search_later(&mut self, cx: &mut Context<Self>) {
        self.active = None;
        cx.notify();
        let wait = cx.background_executor().timer(SEARCH_DELAY);
        self.typing = Some(cx.spawn(async move |this, cx| {
            wait.await;
            this.update(cx, Self::search_now).ok();
        }));
    }

    fn search_now(&mut self, cx: &mut Context<Self>) {
        self.typing = None;
        if self.search.value(cx).trim() != self.query {
            self.read(cx);
        }
    }

    /// Enter: the GIF the arrow keys are on, else the search without the
    /// wait.
    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.active {
            Some(at) => self.pick(at, window, cx),
            None => self.search_now(cx),
        }
    }

    /// Reads the search from its first page.
    fn read(&mut self, cx: &mut Context<Self>) {
        self.query = self.search.value(cx).trim().to_owned();
        self.gifs.clear();
        (self.next, self.pages, self.stalled) = (None, 0, false);
        (self.active, self.reading) = (None, None);
        self.load = Load::Reading;
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        cx.notify();
        if may_load(&self.key, cx) {
            GifDesk::read_saved(self.session, cx);
            self.ask(None, cx);
        }
    }

    /// The next page, unless one is on its way.
    fn read_more(&mut self, cx: &mut Context<Self>) {
        if self.reading.is_none()
            && !self.stalled
            && let Some(pos) = self.next.clone()
        {
            self.ask(Some(pos), cx);
        }
    }

    fn ask(&mut self, pos: Option<String>, cx: &mut Context<Self>) {
        let page = GifDesk::page(self.session, self.query.clone(), pos, cx);
        self.reading = Some(cx.spawn(async move |this, cx| {
            let page = page.await;
            this.update(cx, |this, cx| {
                this.reading = None;
                this.take(page, cx);
                cx.notify();
            })
            .ok();
        }));
    }

    fn take(&mut self, page: Result<GifPage, GifError>, cx: &mut Context<Self>) {
        let page = match page {
            Ok(page) => page,
            Err(GifError::Disabled) => {
                self.load = Load::Disabled;
                return;
            }
            Err(_) => {
                if self.gifs.is_empty() {
                    self.load = Load::Failed;
                }
                self.stalled = true;
                let wait = cx.background_executor().timer(RETRY_AFTER);
                self.reading = Some(cx.spawn(async move |this, cx| {
                    wait.await;
                    this.update(cx, |this, _| {
                        (this.stalled, this.reading) = (false, None);
                    })
                    .ok();
                }));
                return;
            }
        };
        self.pages += 1;
        let before = self.gifs.len();
        for gif in page.gifs {
            if !self.gifs.iter().any(|g| g.url == gif.url) {
                self.gifs.push(gif);
            }
        }
        // A page without a new GIF ends it: a provider that ignores the
        // place would send the first page for ever.
        let first_empty = self.pages == 1 && self.gifs.is_empty();
        let news = self.gifs.len() > before || first_empty;
        self.next = page.next.filter(|_| news && self.pages < MAX_PAGES);
        if first_empty && self.next.is_some() {
            self.read_more(cx);
        } else {
            self.load = Load::Ready;
        }
    }

    fn show_favorites(&mut self, on: bool, cx: &mut Context<Self>) {
        self.favorites = on;
        self.active = None;
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        cx.notify();
    }

    fn pick(&self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(gif) = self.cells(cx).into_iter().nth(at) else {
            return;
        };
        let on_pick = Rc::clone(&self.on_pick);
        // The popup closes, which may not happen inside its own update.
        window.defer(cx, move |window, cx| on_pick(gif, window, cx));
    }

    fn supports_favorites(&self, cx: &App) -> bool {
        GifDesk::get(cx).is_some_and(|d| d.saved.read(cx).supported(self.session))
    }

    /// Saves the GIF `at`, or takes it out.
    fn star(&mut self, at: usize, cx: &mut Context<Self>) {
        let Some(gif) = self.cells(cx).into_iter().nth(at) else {
            return;
        };
        GifDesk::toggle(self.session, gif, cx);
        let left = self.cells(cx).len();
        self.active = self.active.filter(|_| left > 0).map(|n| n.min(left - 1));
        cx.notify();
    }

    /// A key while the picker has the focus: the arrows go through the
    /// grid, F saves the GIF they are on. Returns whether it was used.
    pub(super) fn key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let in_grid = self.grid_focus.is_focused(window);
        let in_search = self.search.is_focused(window, cx) && !self.search.is_composing(cx);
        if !in_grid && !in_search {
            return false;
        }
        match (key, self.active) {
            ("f", Some(at)) if self.supports_favorites(cx) => {
                self.star(at, cx);
                return true;
            }
            // The field reports its own Enter.
            ("enter", Some(at)) if in_grid => {
                self.pick(at, window, cx);
                return true;
            }
            _ => {}
        }
        let mut rows = GridRows::<()>::default();
        rows.push(None, self.cells(cx).len(), COLUMNS);
        let Some(to) = rows.step(self.active, key) else {
            return false;
        };
        self.active = to.map(|(n, _)| n);
        let row = to.map_or(0, |(_, row)| row);
        self.scroll.scroll_to_item(row, ScrollStrategy::Nearest);
        cx.notify();
        true
    }

    /// Trending | Favorites, and who the GIFs come from.
    fn head(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let chip = |id: &'static str, label: Key, favorites: bool, cx: &mut Context<Self>| {
            let on = self.favorites == favorites;
            pressable(div().id(id), cx)
                .debug_selector(move || id.into())
                .px(px(10.))
                .py(px(3.))
                .rounded_full()
                .cursor_pointer()
                .text_color(if on { c.text_normal } else { c.text_muted })
                .when(on, |d| d.bg(c.bg_active))
                .hover(move |d| d.text_color(c.text_normal))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.show_favorites(favorites, cx);
                    this.focus(window, cx);
                }))
                .child(Text::new(label).resolve())
        };
        let chips = self.supports_favorites(cx).then(|| {
            [
                chip("gifs-trending", Key::GifTrending, false, cx),
                chip("gifs-favorites", Key::GifFavorites, true, cx),
            ]
        });
        div()
            .px(t.space.s2)
            .pb(t.space.s2)
            .flex()
            .items_center()
            .gap(px(4.))
            .text_size(t.text.sm)
            .children(chips.into_iter().flatten())
            .child(div().flex_1())
            .child(
                div()
                    .text_size(t.text.xs)
                    .text_color(c.text_faint)
                    .child(Text::new(Key::GifAttribution).resolve()),
            )
            .into_any_element()
    }

    /// What stands in for the grid; `None` when the grid shows.
    fn instead(&self, count: usize, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = *Theme::of(cx);
        let place = div()
            .flex_1()
            .p(t.space.s4)
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(t.space.s3)
            .text_center()
            .text_size(t.text.sm)
            .text_color(t.colors.text_muted);
        let line = |id: &'static str, key: Key| {
            div()
                .debug_selector(move || id.into())
                .child(Text::new(key).resolve())
        };
        if !may_load(&self.key, cx) {
            let me = cx.entity().downgrade();
            let (shell, key) = (self.shell.clone(), Arc::clone(&self.key));
            let load = Button::new("gifs-load", ButtonKind::Secondary, Text::new(Key::GifLoad))
                .leading_icon(IconName::Shield)
                .on_click(move |window, cx| {
                    let me = me.clone();
                    let then: external::Then = Rc::new(move |window, cx| {
                        me.update(cx, |this, cx| {
                            this.read(cx);
                            this.focus(window, cx);
                        })
                        .ok();
                    });
                    external::press(&shell, &key, &PICKER_ITEM.into(), Some(then), window, cx);
                });
            let load = div().debug_selector(|| "gifs-load".into()).child(load);
            return Some(place.child(load).into_any_element());
        }
        if self.favorites {
            return (count == 0).then(|| {
                place
                    .child(line("gifs-no-favorites", Key::GifFavoritesEmpty))
                    .into_any_element()
            });
        }
        let shown = match self.load {
            Load::Ready if count > 0 => return None,
            Load::Ready => place.child(line("gifs-none", Key::GifNone)),
            Load::Reading => place.child(line("gifs-loading", Key::GifLoading)),
            Load::Disabled => place.child(line("gifs-disabled", Key::GifDisabled)),
            Load::Failed => {
                let me = cx.entity().downgrade();
                let retry = Button::new(
                    "gifs-retry",
                    ButtonKind::Secondary,
                    Text::new(Key::SendRetry),
                )
                .small()
                .on_click(move |window, cx| {
                    me.update(cx, |this, cx| {
                        this.read(cx);
                        this.focus(window, cx);
                    })
                    .ok();
                });
                place
                    .child(line("gifs-failed", Key::GifFailed))
                    .child(div().debug_selector(|| "gifs-retry".into()).child(retry))
            }
        };
        Some(shown.into_any_element())
    }

    fn grid(&self, gifs: Vec<Gif>, cx: &mut Context<Self>) -> AnyElement {
        let mut rows = GridRows::<()>::default();
        rows.push(None, gifs.len(), COLUMNS);
        let rows = rows.rows;
        let (session, key, active) = (self.session, Arc::clone(&self.key), self.active);
        let me = cx.entity().downgrade();
        let saved = GifDesk::get(cx).map(|d| d.saved);
        let starred = self.supports_favorites(cx);
        let pages = !self.favorites && self.next.is_some();
        let count = rows.len();
        let grid = uniform_list("gif-grid", count, move |range, window, cx| {
            if pages && range.end + ROWS_AHEAD >= count {
                let me = me.clone();
                cx.defer(move |cx| {
                    me.update(cx, Self::read_more).ok();
                });
            }
            range
                .map(|ix| {
                    let GridRow::Cells(cells) = &rows[ix] else {
                        return div().into_any_element();
                    };
                    let cells = cells.clone().map(|n| {
                        let gif = &gifs[n];
                        let on = saved
                            .as_ref()
                            .is_some_and(|s| s.read(cx).has(session, &gif.url));
                        let picture = thumb(
                            session,
                            &key,
                            &gif.preview,
                            CELL,
                            &format!("pick-{n}"),
                            window,
                            cx,
                        );
                        cell(
                            &me,
                            n,
                            gif,
                            picture,
                            starred.then_some(on),
                            active == Some(n),
                            cx,
                        )
                    });
                    div()
                        .h(px(CELL.1 + GAP))
                        .flex()
                        .gap(px(GAP))
                        .children(cells.collect::<Vec<_>>())
                        .into_any_element()
                })
                .collect::<Vec<_>>()
        })
        .track_scroll(&self.scroll)
        .px(Theme::of(cx).space.s2);
        barred_list(grid, &self.scroll, Bar::List)
            .flex_1()
            .min_h_0()
            .into_any_element()
    }
}

/// One GIF: a click picks it, its star saves it. `saved` is `None` where the
/// server keeps none.
fn cell(
    me: &WeakEntity<GifPicker>,
    n: usize,
    gif: &Gif,
    picture: AnyElement,
    saved: Option<bool>,
    active: bool,
    cx: &App,
) -> AnyElement {
    let t = *Theme::of(cx);
    let c = t.colors;
    let group = SharedString::from(format!("gif-{n}"));
    let star = saved.map(|on| {
        let me = me.clone();
        let label = if on {
            Key::GifUnfavorite
        } else {
            Key::GifFavorite
        };
        over_picture(div(), cx)
            .id(ElementId::NamedInteger("gif-star".into(), n as u64))
            .debug_selector(move || format!("gif-star-{n}-{}", if on { "on" } else { "off" }))
            .absolute()
            .top(px(4.))
            .right(px(4.))
            .size(px(24.))
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .when(on, |d| d.text_color(c.yellow))
            .when(!on && !active, |d| {
                d.opacity(0.).group_hover(group.clone(), |d| d.opacity(1.))
            })
            .tooltip(tooltip(Text::new(label).resolve()))
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                me.update(cx, |p, cx| p.star(n, cx)).ok();
            })
            .child(
                icon(if on {
                    IconName::StarFill
                } else {
                    IconName::Star
                })
                .size(px(14.)),
            )
    });
    let me = me.clone();
    div()
        .id(ElementId::NamedInteger("gif".into(), n as u64))
        .debug_selector(move || format!("gif-{n}"))
        .group(group)
        .relative()
        .w(px(CELL.0))
        .h(px(CELL.1))
        .rounded(t.radius.sm)
        .overflow_hidden()
        .cursor_pointer()
        .border_2()
        .border_color(if active {
            c.accent
        } else {
            gpui::transparent_black()
        })
        .hover(move |d| d.border_color(c.accent))
        .when(!gif.title.is_empty(), |d| {
            d.tooltip(tooltip(owncord_ui::UserText::new(&*gif.title).0))
        })
        .on_click(move |_, window, cx| {
            me.update(cx, |p, cx| p.pick(n, window, cx)).ok();
        })
        .child(picture)
        .children(star)
        .into_any_element()
}

impl Render for GifPicker {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *Theme::of(cx);
        let gifs = self.cells(cx);
        let body = match self.instead(gifs.len(), cx) {
            Some(instead) => instead,
            None => self.grid(gifs, cx),
        };
        let usable = self.load != Load::Disabled;
        div()
            .debug_selector(|| "gif-picker".into())
            .size_full()
            .flex()
            .flex_col()
            .when(usable && !self.favorites, |d| {
                let search = self.search.render_search("gif-search".into(), cx);
                d.child(div().p(t.space.s2).child(search))
            })
            .when(self.favorites, |d| {
                d.track_focus(&self.grid_focus).pt(t.space.s2)
            })
            .when(usable, |d| d.child(self.head(cx)))
            .child(body)
    }
}
