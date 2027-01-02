//! The stickers of the popup (UI-124): a search, the ones sent last and
//! every sticker of the server. Rules as the current client's (J3vb/OwnCord
//! `Client/src/features/messaging/StickerPicker.ts`).

use std::rc::Rc;
use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, Context, ElementId, Entity, FontWeight,
    InteractiveElement as _, IntoElement, ListAlignment, ListState, ObjectFit, ParentElement as _,
    Render, StatefulInteractiveElement as _, Styled as _, StyledImage as _, Subscription,
    WeakEntity, Window, div, img, list, px,
};
use owncord_client::images::{ImageSource, ImageState};
use owncord_client::types::{SessionId, StickerRow};
use owncord_services::Pictures;
use owncord_ui::kit::{IconName, icon, tooltip};
use owncord_ui::scroll_bar::{Bar, barred_list};
use owncord_ui::{FieldEvent, Key, Text, TextField, Theme, UserText};
use owncord_viewmodel::autocomplete::MentionSource;
use owncord_viewmodel::{Right, ViewModels};

use super::gif::{Place, overlay, player};
use super::picker_grid::{GridRow, GridRows};

const COLUMNS: usize = 4;
const CELL: f32 = 78.;
const PICTURE: f32 = 64.;

/// Takes the sticker that was picked.
pub(super) type OnPick = Rc<dyn Fn(Arc<StickerRow>, &mut Window, &mut App)>;

/// The sticker tab.
pub struct StickerPicker {
    models: Entity<ViewModels>,
    session: SessionId,
    on_pick: OnPick,
    search: TextField,
    /// The cells, in order: Recent, then all of them; or what a search hit.
    cells: Rc<Vec<Arc<StickerRow>>>,
    rows: Rc<GridRows<Key>>,
    list: ListState,
    /// The cell the arrow keys are on.
    active: Option<usize>,
    _subs: Vec<Subscription>,
}

/// Whether `sticker` is one `query` looks for: its name or its emoji.
fn matches(sticker: &StickerRow, query: &str) -> bool {
    sticker.name.to_lowercase().contains(query)
        || sticker.emoji.as_ref().is_some_and(|e| e.contains(query))
}

impl StickerPicker {
    pub(super) fn new(
        models: Entity<ViewModels>,
        session: SessionId,
        on_pick: OnPick,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<Self> {
        let search = TextField::new(Text::new(Key::StickerSearch), false, window, cx);
        cx.new(|cx| {
            let mut subs = vec![
                search.subscribe(window, cx, |this: &mut Self, ev, window, cx| match ev {
                    FieldEvent::Changed => this.rebuild(cx),
                    FieldEvent::Submit => this.pick(this.active.unwrap_or(0), window, cx),
                }),
            ];
            // The server's stickers changed (the server list says so).
            let servers = models.read(cx).servers.clone();
            subs.push(cx.observe(&servers, |this, _, cx| this.rebuild(cx)));
            if let Some(tick) = Pictures::tick(cx) {
                subs.push(cx.observe(&tick, |_, _, cx| cx.notify()));
            }
            let mut picker = Self {
                models,
                session,
                on_pick,
                search,
                cells: Rc::default(),
                rows: Rc::default(),
                list: ListState::new(0, ListAlignment::Top, px(200.)),
                active: None,
                _subs: subs,
            };
            picker.rebuild(cx);
            picker
        })
    }

    pub(super) fn focus(&self, window: &mut Window, cx: &mut App) {
        self.search.focus(window, cx);
    }

    /// Where the search is typed (tests).
    pub fn search(&self) -> &TextField {
        &self.search
    }

    /// The names of the stickers shown, in order (tests).
    pub fn shown(&self) -> Vec<String> {
        self.cells.iter().map(|s| s.name.to_string()).collect()
    }

    /// Lists the stickers again, unless they are the ones on show.
    fn rebuild(&mut self, cx: &mut Context<Self>) {
        let query = self.search.value(cx).trim().to_lowercase();
        let m = self.models.read(cx);
        let all = m.stickers(self.session);
        let mut recent = Vec::new();
        if query.is_empty()
            && let Some(server) = m.servers.read(cx).entry(self.session)
            && let Some(user) = server.user
        {
            let layout = m.layout.read(cx);
            let ids = layout.recent_stickers(&server.key, user).iter();
            recent.extend(ids.filter_map(|id| all.iter().find(|s| s.id == *id).cloned()));
        }
        let (recents, mut cells) = (recent.len(), recent);
        cells.extend(all.iter().filter(|s| matches(s, &query)).cloned());
        if *self.cells == cells && !cells.is_empty() {
            return;
        }
        let mut rows = GridRows::default();
        rows.push(Some(Key::StickerRecent), recents, COLUMNS);
        let heading = query.is_empty().then_some(Key::StickerAll);
        rows.push(heading, cells.len() - recents, COLUMNS);
        self.list.reset(rows.rows.len());
        (self.cells, self.rows) = (Rc::new(cells), Rc::new(rows));
        self.active = None;
        cx.notify();
    }

    fn pick(&self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(sticker) = self.cells.get(at).cloned() else {
            return;
        };
        let on_pick = Rc::clone(&self.on_pick);
        // The popup closes, which may not happen inside its own update.
        window.defer(cx, move |window, cx| on_pick(sticker, window, cx));
    }

    /// An arrow key while the search has the focus. Returns whether it
    /// moved through the stickers.
    pub(super) fn key(&mut self, key: &str, window: &Window, cx: &mut Context<Self>) -> bool {
        if !self.search.is_focused(window, cx) || self.search.is_composing(cx) {
            return false;
        }
        let Some(to) = self.rows.step(self.active, key) else {
            return false;
        };
        self.active = to.map(|(n, _)| n);
        let row = to.map_or(0, |(_, row)| row);
        self.list.scroll_to_reveal_item(row);
        cx.notify();
        true
    }

    /// Whether the viewer may add stickers.
    fn may_add(&self, cx: &App) -> bool {
        let m = self.models.read(cx);
        let members = m.shown_members().read(cx);
        let me = m.servers.read(cx).user(self.session);
        let mine = (members.members().iter()).find(|x| Some(x.user) == me);
        members.session() == Some(self.session)
            && mine.is_some_and(|mine| {
                MentionSource {
                    members: &[],
                    roles: members.roles(),
                    my_roles: &mine.row.role_ids,
                    recent_authors: &[],
                    me,
                }
                .may(Right::MANAGE_SERVER)
            })
    }

    /// Why there is nothing to pick from.
    fn empty(&self, cx: &App) -> AnyElement {
        let t = *Theme::of(cx);
        let none = self.models.read(cx).stickers(self.session).is_empty();
        let (id, text) = if none {
            ("stickers-none", Key::StickerNone)
        } else {
            ("stickers-no-match", Key::StickerNoMatch)
        };
        div()
            .debug_selector(move || id.into())
            .flex_1()
            .p(t.space.s4)
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(t.space.s2)
            .text_center()
            .text_color(t.colors.text_muted)
            .child(Text::new(text).resolve())
            .when(none && self.may_add(cx), |d| {
                d.child(
                    div()
                        .debug_selector(|| "stickers-hint".into())
                        .text_size(t.text.sm)
                        .child(Text::new(Key::StickerNoneHint).resolve()),
                )
            })
            .into_any_element()
    }
}

/// One sticker of the grid.
fn cell(
    me: &WeakEntity<StickerPicker>,
    session: SessionId,
    n: usize,
    sticker: &StickerRow,
    active: bool,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let t = *Theme::of(cx);
    let c = t.colors;
    let side = (PICTURE * window.scale_factor()).ceil().clamp(1., 4096.) as u32;
    let source = ImageSource::sticker(sticker.id);
    let playable = Pictures::animation(session, source.clone(), (side, side), cx);
    let owner = format!("pick-sticker-{n}");
    let gif = player(playable, &owner, Place::Picker, window, cx);
    let glyph = |name| icon(name).size(px(20.)).text_color(c.text_micro);
    let place = div()
        .relative()
        .size(px(PICTURE))
        .flex()
        .items_center()
        .justify_center();
    let picture = match Pictures::get(session, source, (side, side), cx) {
        ImageState::Ready(image) => {
            let frame = gif.as_ref().and_then(|g| g.read(cx).frame());
            place
                .child(
                    img(frame.unwrap_or(image))
                        .size_full()
                        .object_fit(ObjectFit::Contain),
                )
                .children(gif.iter().flat_map(|g| overlay(g, &owner, cx)))
        }
        ImageState::Failed(_) => place.child(glyph(IconName::ImageOff)),
        ImageState::Loading => place.child(glyph(IconName::Sticker)),
    };
    let me = me.clone();
    div()
        .id(ElementId::NamedInteger("pick-sticker".into(), n as u64))
        .debug_selector(move || owner)
        .size(px(CELL))
        .flex()
        .items_center()
        .justify_center()
        .rounded(t.radius.sm)
        .cursor_pointer()
        .hover(move |d| d.bg(c.bg_hover))
        .when(active, |d| {
            d.bg(c.bg_hover).border_2().border_color(c.accent)
        })
        .tooltip(tooltip(UserText::new(&*sticker.name).0))
        .when_some(gif, |d, gif| {
            d.on_hover(move |on, _, cx| gif.update(cx, |g, cx| g.set_hovered(*on, cx)))
        })
        .on_click(move |_, window, cx| {
            me.update(cx, |p, cx| p.pick(n, window, cx)).ok();
        })
        .child(picture)
        .into_any_element()
}

impl Render for StickerPicker {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *Theme::of(cx);
        let body = if self.cells.is_empty() {
            self.empty(cx)
        } else {
            let (cells, rows) = (Rc::clone(&self.cells), Rc::clone(&self.rows));
            let (me, session, active) = (cx.entity().downgrade(), self.session, self.active);
            let grid = list(self.list.clone(), move |ix, window, cx| {
                let t = *Theme::of(cx);
                match rows.rows.get(ix) {
                    Some(GridRow::Heading(key)) => div()
                        .px(t.space.s1)
                        .pt(t.space.s2)
                        .pb(t.space.s1)
                        .text_size(t.text.xs)
                        .font_weight(FontWeight::BOLD)
                        .text_color(t.colors.text_muted)
                        .child(Text::new(*key).resolve().to_uppercase())
                        .into_any_element(),
                    Some(GridRow::Cells(range)) => {
                        let row = range.clone().map(|n| {
                            cell(&me, session, n, &cells[n], active == Some(n), window, cx)
                        });
                        div()
                            .flex()
                            .children(row.collect::<Vec<_>>())
                            .into_any_element()
                    }
                    None => div().into_any_element(),
                }
            })
            .px(t.space.s2);
            barred_list(grid, &self.list, Bar::List)
                .flex_1()
                .min_h_0()
                .into_any_element()
        };
        let search = !self.models.read(cx).stickers(self.session).is_empty();
        div()
            .debug_selector(|| "sticker-picker".into())
            .size_full()
            .flex()
            .flex_col()
            .when(search, |d| {
                let search = self.search.render_search("sticker-search".into(), cx);
                d.child(div().p(t.space.s2).child(search))
            })
            .child(body)
    }
}
