//! The media window (UI-98): the files posted in the main pane's channel, in
//! a pop-out. Pictures and videos stand in a grid, the other files in a
//! list, both under their months; a search, who posted them, the order and a
//! list of months narrow them down. A press on one shows its message.
//!
//! What it shows is that of J3vb/OwnCord (AGPL-3.0):
//! `Client/src/features/messaging/{ChannelMediaGallery,channelMediaView}.ts`.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    AnyElement, App, AppContext as _, Context, ElementId, Entity, FontWeight,
    InteractiveElement as _, IntoElement, ObjectFit, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, StyledImage as _, Subscription, Task, WeakEntity,
    Window, div, img, list, prelude::FluentBuilder as _, px,
};
use owncord_client::channel_media::{ChannelMediaItem, MediaKind, MediaOrder};
use owncord_client::images::ImageState;
use owncord_client::my_uploads::StorageUsage;
use owncord_client::types::{ChannelId, MessageId, SessionId, UserId, WindowKey};
use owncord_client::uploads::is_spoiler_name;
use owncord_services::Pictures;
use owncord_ui::kit::{IconName, icon};
use owncord_ui::{
    Button, ButtonKind, FieldEvent, Key, MenuItem, Text, TextField, Theme, UserText, file_icon,
};
use owncord_viewmodel::media_layout::{self, Tile};
use owncord_viewmodel::media_pages::{COLUMNS, MediaFoot, MediaPages, MediaRow, month_label};
use owncord_viewmodel::{Popout, SettingsTab, ViewModels, files, server_date};

use super::pictures::decode_box;
use super::popout::{Frame, card};
use super::shell::ServerShell;
use super::virtual_rows::VirtualRows;
use crate::ChatActions;

/// Quiet time after the last typed letter before the names are searched.
pub const SEARCH_DELAY: Duration = Duration::from_millis(300);

/// A picture's place, px; the width is what the grid makes of it.
const TILE_WIDTH: f32 = 150.;
const TILE_HEIGHT: f32 = 112.;
const MONTHS_WIDTH: f32 = 92.;
/// The next page is read when a row this near the end is drawn.
const AHEAD: usize = 4;

/// The files of one channel, while they are shown.
pub(crate) struct MediaWindow {
    models: Entity<ViewModels>,
    chat: Rc<dyn ChatActions>,
    shell: WeakEntity<ServerShell>,
    session: SessionId,
    channel: ChannelId,
    pages: MediaPages,
    rows: Rc<[MediaRow]>,
    drawn: VirtualRows<MediaRow>,
    /// The spoilers uncovered, by file.
    uncovered: HashSet<String>,
    search: TextField,
    typing: Option<Task<()>>,
    usage: Option<StorageUsage>,
    /// The reads on their way; a newer one drops the older, so an answer
    /// never lands under other filters.
    page: Task<()>,
    months: Task<()>,
    storage: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl MediaWindow {
    fn new(
        (models, chat, shell): (
            Entity<ViewModels>,
            Rc<dyn ChatActions>,
            WeakEntity<ServerShell>,
        ),
        (session, channel): (SessionId, ChannelId),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search = TextField::new(Text::new(Key::MediaSearch), false, window, cx);
        let messages = models.update(cx, |m, cx| m.window(WindowKey(channel), cx));
        let mut subscriptions = vec![
            search.subscribe(window, cx, |this: &mut Self, event, _, cx| match event {
                FieldEvent::Changed => this.search_later(cx),
                FieldEvent::Submit => this.search_now(cx),
            }),
            cx.observe(&messages, |this, messages, cx| {
                let messages = messages.read(cx);
                // A message or one of its files was deleted.
                let gone = this.pages.drop_gone(|item| {
                    messages.was_deleted(item.message_id)
                        || messages.row_by_id(item.message_id).is_some_and(|m| {
                            let files = &m.row.attachments;
                            !files.iter().any(|a| a.id == item.attachment.id)
                        })
                });
                if gone {
                    this.redraw(cx);
                }
            }),
        ];
        if let Some(tick) = Pictures::tick(cx) {
            subscriptions.push(cx.observe(&tick, |_, _, cx| cx.notify()));
        }
        let pages = MediaPages::new(models.read(cx).tz());
        let mut this = Self {
            models,
            chat,
            shell,
            session,
            channel,
            pages,
            rows: Rc::default(),
            drawn: VirtualRows::new(),
            uncovered: HashSet::new(),
            search,
            typing: None,
            usage: None,
            page: Task::ready(()),
            months: Task::ready(()),
            storage: None,
            _subscriptions: subscriptions,
        };
        this.refiltered(cx);
        this
    }

    /// The names of the files shown (tests).
    pub fn names(&self) -> Vec<&str> {
        let items = self.pages.items().iter();
        items.map(|i| i.attachment.filename.as_str()).collect()
    }

    /// Takes the rows as they are now.
    fn redraw(&mut self, cx: &mut Context<Self>) {
        self.rows = self.pages.rows(self.models.read(cx).tz()).into();
        self.drawn.sync(self.rows.to_vec());
        cx.notify();
    }

    /// The filters changed: the months and the files are read again.
    fn refiltered(&mut self, cx: &mut Context<Self>) {
        let (channel, query) = (self.channel, self.pages.query().clone());
        let months = self
            .chat
            .load_media_months(self.session, channel, query, cx);
        self.months = cx.spawn(async move |this, cx| {
            let months = months.await.map(|m| m.months).unwrap_or_default();
            this.update(cx, |this, cx| {
                this.pages.land_months(months);
                cx.notify();
            })
            .ok();
        });
        self.restarted(cx);
    }

    /// The list starts over.
    fn restarted(&mut self, cx: &mut Context<Self>) {
        self.redraw(cx);
        self.read(cx);
    }

    /// Reads the next page, or the failed one again.
    fn read(&mut self, cx: &mut Context<Self>) {
        let Some(query) = self.pages.start() else {
            return;
        };
        let page = (self.chat).load_media(self.session, self.channel, query, cx);
        self.page = cx.spawn(async move |this, cx| {
            let page = page.await;
            this.update(cx, |this, cx| {
                this.pages.land(page);
                this.redraw(cx);
                // No row is drawn that would ask for the next page.
                if this.rows.is_empty() && this.pages.wants_more() {
                    this.read(cx);
                }
            })
            .ok();
        });
        cx.notify();
    }

    fn search_later(&mut self, cx: &mut Context<Self>) {
        let wait = cx.background_executor().timer(SEARCH_DELAY);
        self.typing = Some(cx.spawn(async move |this, cx| {
            wait.await;
            this.update(cx, Self::search_now).ok();
        }));
    }

    fn search_now(&mut self, cx: &mut Context<Self>) {
        self.typing = None;
        let name = self.search.value(cx).trim().to_owned();
        if self.pages.set_name(&name) {
            self.refiltered(cx);
        }
    }

    fn set_kind(&mut self, kind: MediaKind, cx: &mut Context<Self>) {
        if self.pages.set_kind(kind) {
            self.refiltered(cx);
        }
        if kind == MediaKind::Files && self.usage.is_none() {
            let usage = self.chat.load_storage(self.session, cx);
            self.storage = Some(cx.spawn(async move |this, cx| {
                let usage = usage.await;
                this.update(cx, |this, cx| {
                    this.usage = usage;
                    cx.notify();
                })
                .ok();
            }));
        }
    }

    fn set_from(&mut self, from: Option<UserId>, cx: &mut Context<Self>) {
        if self.pages.set_from(from) {
            self.refiltered(cx);
        }
    }

    fn set_order(&mut self, order: MediaOrder, cx: &mut Context<Self>) {
        if self.pages.set_order(order) {
            self.restarted(cx);
        }
    }

    fn jump(&mut self, month: &str, cx: &mut Context<Self>) {
        self.pages.jump(month);
        self.restarted(cx);
    }

    /// A press on a file: a covered spoiler is uncovered first, as in the
    /// chat; otherwise the message is shown.
    fn press(&mut self, file: &str, message: MessageId, cx: &mut Context<Self>) {
        let item = self.pages.items().iter().find(|i| i.attachment.id == file);
        if item.is_some_and(|i| self.covered(i)) {
            self.uncovered.insert(file.to_owned());
            cx.notify();
            return;
        }
        let channel = self.channel;
        let shell = self.shell.clone();
        cx.defer(move |cx| {
            let jump = |s: &mut ServerShell, cx: &mut Context<ServerShell>| {
                s.close_popout(cx);
                s.jump_to(channel, message, cx);
            };
            shell.update(cx, jump).ok();
        });
    }

    fn covered(&self, item: &ChannelMediaItem) -> bool {
        let a = &item.attachment;
        self.pages.query().kind == MediaKind::Media
            && is_spoiler_name(&a.filename)
            && !self.uncovered.contains(&a.id)
    }

    /// The members, by name.
    fn people(&self, cx: &App) -> Vec<(UserId, SharedString)> {
        let members = self.models.read(cx).shown_members().read(cx);
        if members.session() != Some(self.session) {
            return Vec::new();
        }
        let all = members.members().iter();
        all.map(|m| (m.user, m.name.to_string().into())).collect()
    }

    fn tabs(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let t = *Theme::of(cx);
        let c = t.colors;
        let tab = |kind: MediaKind, id: &'static str, label: Key| {
            let on = self.pages.query().kind == kind;
            div()
                .id(id)
                .debug_selector(move || id.into())
                .px(t.space.s3)
                .py(t.space.s2)
                .border_b_2()
                .border_color(if on { c.accent } else { c.bg_secondary })
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(if on { c.header_primary } else { c.text_muted })
                .cursor_pointer()
                .hover(move |s| s.text_color(c.header_primary))
                .on_click(cx.listener(move |this, _, _, cx| this.set_kind(kind, cx)))
                .child(Text::new(label).resolve())
        };
        div()
            .flex()
            .flex_none()
            .px(t.space.s2)
            .border_b_1()
            .border_color(c.border)
            .child(tab(MediaKind::Media, "media-tab-media", Key::MediaTabMedia))
            .child(tab(MediaKind::Files, "media-tab-files", Key::MediaTabFiles))
    }

    /// The search, who posted them, and the order.
    fn toolbar(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let t = *Theme::of(cx);
        let c = t.colors;
        let query = self.pages.query();
        let me = cx.weak_entity();
        let name = query.from.map(|from| {
            let mut people = self.people(cx).into_iter();
            people.find(|(id, _)| *id == from).map(|(_, name)| name)
        });
        let shown = match name {
            Some(name) => UserText::new(name.unwrap_or_default()),
            None => UserText::new(Text::new(Key::MediaAnyone).resolve()),
        };
        let from = Button::user("media-from", ButtonKind::Secondary, shown)
            .small()
            .caret()
            .with_menu_from(move |cx| {
                let pick = |from: Option<UserId>| {
                    let me = me.clone();
                    move |_: &mut Window, cx: &mut App| {
                        me.update(cx, |this, cx| this.set_from(from, cx)).ok();
                    }
                };
                let people = me.upgrade().map(|m| m.read(cx).people(cx));
                let mut items = vec![MenuItem::new(Text::new(Key::MediaAnyone), pick(None))];
                items.extend(
                    (people.unwrap_or_default().into_iter())
                        .map(|(id, name)| MenuItem::user(UserText::new(name), pick(Some(id)))),
                );
                items
            });
        let me = cx.weak_entity();
        let orders = [
            (MediaOrder::Newest, Key::MediaNewest),
            (MediaOrder::Oldest, Key::MediaOldest),
        ];
        let label = match query.order {
            MediaOrder::Newest => Key::MediaNewest,
            MediaOrder::Oldest => Key::MediaOldest,
        };
        let order = Button::new("media-order", ButtonKind::Secondary, Text::new(label))
            .small()
            .caret()
            .with_menu(
                orders
                    .map(|(order, label)| {
                        let me = me.clone();
                        MenuItem::new(Text::new(label), move |_, cx| {
                            me.update(cx, |this, cx| this.set_order(order, cx)).ok();
                        })
                    })
                    .into(),
            );
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(t.space.s2)
            .p(t.space.s3)
            .child(
                div()
                    .debug_selector(|| "media-search".into())
                    .flex_1()
                    .min_w_0()
                    .h(px(28.))
                    .flex()
                    .items_center()
                    .gap(t.space.s1)
                    .px(t.space.s2)
                    .rounded(t.radius.sm)
                    .border_1()
                    .border_color(c.border_control)
                    .bg(c.bg_tertiary)
                    .child(
                        icon(IconName::Search)
                            .size(px(14.))
                            .text_color(c.text_muted),
                    )
                    .child(
                        div()
                            .flex_1()
                            .child(self.search.render_plain("media-search-field".into())),
                    ),
            )
            .child(
                div()
                    .debug_selector(|| "media-from".into())
                    .max_w(px(150.))
                    .child(from),
            )
            .child(
                div()
                    .debug_selector(|| "media-order".into())
                    .flex_none()
                    .child(order),
            )
    }

    /// "312 MB of 1 GB used" with the way to one's own files.
    fn storage_line(&self, cx: &Context<Self>) -> Option<impl IntoElement + use<>> {
        let u = self
            .usage
            .filter(|_| self.pages.query().kind == MediaKind::Files)?;
        let t = *Theme::of(cx);
        let used = files::size_text(u.used_bytes);
        let text = if u.quota_bytes > 0 {
            Text::new(Key::MediaUsed)
                .arg("used", used)
                .arg("quota", files::size_text(u.quota_bytes))
        } else {
            Text::new(Key::MediaUsedNoLimit).arg("used", used)
        };
        let navigator = self.models.read(cx).navigator.clone();
        let shell = self.shell.clone();
        let manage = move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut App| {
            let (navigator, shell) = (navigator.clone(), shell.clone());
            cx.defer(move |cx| {
                shell.update(cx, |s, cx| s.close_popout(cx)).ok();
                navigator.update(cx, |n, cx| {
                    if n.open_settings(SettingsTab::MyUploads) {
                        cx.notify();
                    }
                });
            });
        };
        Some(
            div()
                .debug_selector(|| "media-usage".into())
                .flex()
                .flex_none()
                .gap(t.space.s2)
                .px(t.space.s3)
                .pb(t.space.s2)
                .text_size(t.text.sm)
                .text_color(t.colors.text_muted)
                .child(text.resolve())
                .child(
                    div()
                        .id("media-manage")
                        .debug_selector(|| "media-manage".into())
                        .text_color(t.colors.text_link)
                        .cursor_pointer()
                        .on_click(manage)
                        .child(Text::new(Key::MediaManage).resolve()),
                ),
        )
    }

    /// The months that hold files; a press starts the list there.
    fn month_list(&self, cx: &Context<Self>) -> Option<impl IntoElement + use<>> {
        let months = self.pages.months();
        if months.is_empty() {
            return None;
        }
        let t = *Theme::of(cx);
        let c = t.colors;
        let picked = self.pages.query().month.clone();
        let mut out = Vec::new();
        let mut year = "";
        for (ix, m) in months.iter().enumerate() {
            let of = m.month.split('-').next().unwrap_or_default();
            if of != year {
                year = of;
                let heading = div()
                    .px(t.space.s2)
                    .pt(t.space.s1)
                    .text_size(t.text.xs)
                    .font_weight(FontWeight::BOLD)
                    .text_color(c.text_muted)
                    .child(SharedString::from(of.to_owned()));
                out.push(heading.into_any_element());
            }
            let on = picked.as_ref() == Some(&m.month);
            let month = m.month.clone();
            out.push(
                div()
                    .id(("media-month", ix))
                    .debug_selector(move || format!("media-month-{ix}"))
                    .flex()
                    .justify_between()
                    .px(t.space.s2)
                    .py(px(2.))
                    .rounded(t.radius.sm)
                    .text_size(t.text.sm)
                    .text_color(c.text_normal)
                    .cursor_pointer()
                    .when(on, |d| d.bg(c.bg_active))
                    .when(!on, |d| d.hover(move |s| s.bg(c.bg_hover)))
                    .on_click(cx.listener(move |this, _, _, cx| this.jump(&month, cx)))
                    .child(month_label(&m.month, true).unwrap_or_default())
                    .child(div().text_color(c.text_muted).child(m.count.to_string()))
                    .into_any_element(),
            );
        }
        Some(
            div()
                .id("media-months")
                .debug_selector(|| "media-months".into())
                .flex_none()
                .w(px(MONTHS_WIDTH))
                .h_full()
                .overflow_y_scroll()
                .p(t.space.s1)
                .border_l_1()
                .border_color(c.border)
                .children(out),
        )
    }

    /// Row `ix` of the list; one near the end asks for the next page.
    fn row(&mut self, ix: usize, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        if ix + AHEAD >= self.rows.len() && self.pages.wants_more() {
            let me = cx.weak_entity();
            cx.defer(move |cx| {
                let more = |this: &mut Self, cx: &mut Context<Self>| {
                    if this.pages.wants_more() {
                        this.read(cx);
                    }
                };
                me.update(cx, more).ok();
            });
        }
        let t = *Theme::of(cx);
        let row = div().w_full().px(t.space.s3);
        match self.rows.get(ix) {
            Some(MediaRow::Month(month, _)) => row
                .pt(t.space.s2)
                .pb(t.space.s1)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.colors.header_primary)
                .child(month_label(month, false).unwrap_or_default())
                .into_any_element(),
            Some(&MediaRow::Items(from, to)) => {
                let items = self.pages.items().get(from..to).unwrap_or_default();
                if self.pages.query().kind == MediaKind::Files {
                    let names = self.names_of(items, cx);
                    let files = items.iter().map(|i| self.file(i, &names, cx));
                    return row.children(files).into_any_element();
                }
                let missing = COLUMNS.saturating_sub(items.len());
                let scale = window.scale_factor();
                row.flex()
                    .gap(px(6.))
                    .pb(px(6.))
                    .children(items.iter().map(|i| self.tile(i, scale, cx)))
                    .children((0..missing).map(|_| div().flex_1()))
                    .into_any_element()
            }
            None => row.into_any_element(),
        }
    }

    /// The names of now of who posted `items`.
    fn names_of(&self, items: &[ChannelMediaItem], cx: &App) -> HashMap<UserId, SharedString> {
        let wanted: HashSet<_> = items.iter().map(|i| i.user.id).collect();
        let mut people = self.people(cx);
        people.retain(|(id, _)| wanted.contains(id));
        people.into_iter().collect()
    }

    /// A picture, or a box with the name of a video.
    fn tile(&self, item: &ChannelMediaItem, scale: f32, cx: &Context<Self>) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let a = &item.attachment;
        let (file, message) = (a.id.clone(), item.message_id);
        let selector = format!("media-item-{file}");
        let tile = div()
            .id(ElementId::Name(selector.clone().into()))
            .debug_selector(move || selector.clone())
            .flex_1()
            .min_w_0()
            .h(px(TILE_HEIGHT))
            .rounded(t.radius.md)
            .overflow_hidden()
            .bg(c.bg_tertiary)
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(t.space.s1)
            .text_size(t.text.xs)
            .text_color(c.text_muted)
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| this.press(&file, message, cx)));
        if self.covered(item) {
            let word = Text::new(Key::PictureSpoiler).resolve();
            return tile
                .bg(c.bg_active)
                .font_weight(FontWeight::BOLD)
                .text_color(c.header_primary)
                .child(word)
                .into_any_element();
        }
        let named = |glyph: IconName| {
            let name = UserText::new(&*a.filename).0;
            [
                icon(glyph).size(px(24.)).into_any_element(),
                div()
                    .max_w_full()
                    .px(t.space.s2)
                    .truncate()
                    .child(name)
                    .into_any_element(),
            ]
        };
        if !media_layout::is_picture(a) {
            let glyph = if files::is_video(a) {
                IconName::Play
            } else {
                file_icon(files::kind(a))
            };
            return tile.children(named(glyph)).into_any_element();
        }
        let place = Tile {
            x: 0.,
            y: 0.,
            width: TILE_WIDTH,
            height: TILE_HEIGHT,
        };
        let size = decode_box(a.width.zip(a.height), &place, true, scale);
        let previews = self.models.read(cx).picture_previews(self.session);
        let preview = media_layout::takes_preview(a, previews, size);
        match Pictures::attachment(self.session, &a.id, preview, size, cx) {
            ImageState::Ready(picture) => tile
                .child(img(picture).size_full().object_fit(ObjectFit::Cover))
                .into_any_element(),
            ImageState::Loading => tile
                .child(icon(IconName::Image).size(px(24.)))
                .into_any_element(),
            ImageState::Failed(_) => tile.children(named(IconName::ImageOff)).into_any_element(),
        }
    }

    /// One file: its kind, name, size, who posted it and when.
    fn file(
        &self,
        item: &ChannelMediaItem,
        names: &HashMap<UserId, SharedString>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let a = &item.attachment;
        let m = self.models.read(cx);
        let who = names.get(&item.user.id).cloned();
        let who = UserText::new(who.unwrap_or_else(|| item.user.username.clone().into())).0;
        let mut meta = format!("{} \u{b7} {who}", files::size_text(a.size));
        if let Some(date) = server_date(&item.timestamp, m.times.read(cx), m.tz()) {
            meta.push_str(" \u{b7} ");
            meta.push_str(&date);
        }
        let (file, message) = (a.id.clone(), item.message_id);
        let selector = format!("media-item-{file}");
        div()
            .id(ElementId::Name(selector.clone().into()))
            .debug_selector(move || selector.clone())
            .w_full()
            .flex()
            .items_center()
            .gap(t.space.s3)
            .px(t.space.s2)
            .py(t.space.s2)
            .rounded(t.radius.md)
            .cursor_pointer()
            .hover(move |s| s.bg(c.bg_hover))
            .on_click(cx.listener(move |this, _, _, cx| this.press(&file, message, cx)))
            .child(
                icon(file_icon(files::kind(a)))
                    .flex_none()
                    .size(px(20.))
                    .text_color(c.text_muted),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .truncate()
                            .text_color(c.text_normal)
                            .child(UserText::new(&*a.filename).0),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(t.text.xs)
                            .text_color(c.text_muted)
                            .child(meta),
                    ),
            )
            .into_any_element()
    }

    /// The line under the files, with Retry after a page that did not come.
    fn foot(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let (key, id) = match (self.pages.foot(), self.pages.query().kind) {
            (MediaFoot::None, _) => return None,
            (MediaFoot::Loading, _) => (Key::MediaLoading, "media-loading"),
            (MediaFoot::Failed, _) => (Key::MediaFailed, "media-failed"),
            (MediaFoot::NoMatch, _) => (Key::MediaNoMatch, "media-no-match"),
            (MediaFoot::Empty, MediaKind::Media) => (Key::MediaEmpty, "media-empty"),
            (MediaFoot::Empty, MediaKind::Files) => (Key::MediaEmptyFiles, "media-empty"),
        };
        let t = *Theme::of(cx);
        let me = cx.weak_entity();
        let retry = (self.pages.foot() == MediaFoot::Failed).then(|| {
            div().debug_selector(|| "media-retry".into()).child(
                Button::new(
                    "media-retry",
                    ButtonKind::Secondary,
                    Text::new(Key::ThreadsRetry),
                )
                .small()
                .on_click(move |_, cx| {
                    me.update(cx, |this, cx| this.read(cx)).ok();
                }),
            )
        });
        Some(
            div()
                .debug_selector(move || id.into())
                .flex_none()
                .flex()
                .flex_col()
                .items_center()
                .gap(t.space.s2)
                .p(t.space.s4)
                .text_size(t.text.sm)
                .text_color(t.colors.text_muted)
                .child(Text::new(key).resolve())
                .children(retry)
                .into_any_element(),
        )
    }
}

impl Render for MediaWindow {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let me = cx.entity();
        let rows = (!self.rows.is_empty()).then(|| {
            list(self.drawn.list(), move |ix, window, cx| {
                me.update(cx, |this, cx| this.row(ix, window, cx))
            })
            .flex_1()
            .min_h_0()
        });
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(self.tabs(cx))
            .child(self.toolbar(cx))
            .children(self.storage_line(cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .flex()
                            .flex_col()
                            .children(rows)
                            .children(self.foot(cx)),
                    )
                    .children(self.month_list(cx)),
            )
    }
}

impl ServerShell {
    /// Follows the navigator: opens the media window for the channel the
    /// pop-out shows, and drops it with its reads when that closes.
    pub(crate) fn sync_media(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let nav = self.models.read(cx).navigator.read(cx);
        let shown = nav.session().zip(nav.popout_channel(Popout::Media));
        let open = self.media.as_ref().map(|m| m.read(cx));
        if shown == open.map(|m| (m.session, m.channel)) {
            return;
        }
        let parts = (self.models.clone(), Rc::clone(&self.chat), cx.weak_entity());
        self.media = shown.map(|place| cx.new(|cx| MediaWindow::new(parts, place, window, cx)));
        cx.notify();
    }

    /// The names of the files the media window lists, `None` while it is
    /// closed (tests).
    pub fn media_names(&self, cx: &App) -> Option<Vec<String>> {
        let media = self.media.as_ref()?.read(cx);
        Some(media.names().into_iter().map(Into::into).collect())
    }
}

/// The media window in its pop-out, or `None` while it is closed.
pub(crate) fn media_popout(
    shell: &ServerShell,
    window: &Window,
    cx: &mut Context<ServerShell>,
) -> Option<AnyElement> {
    let media = shell.media.clone()?;
    let (session, channel) = {
        let m = media.read(cx);
        (m.session, m.channel)
    };
    let m = shell.models.read(cx);
    let tree = m.shown_tree().read(cx);
    let name = tree
        .channel(channel)
        .filter(|_| tree.session() == Some(session))
        .map(|c| Text::new(Key::ThreadIn).arg("channel", c.name.to_string()));
    let frame = Frame {
        id: "media-panel",
        icon: IconName::Image,
        title: Key::MediaTitle,
        close: Key::MediaClose,
        count: None,
        about: name.map(|n| n.resolve()),
    };
    Some(card(
        shell,
        frame,
        media.into_any_element(),
        true,
        window,
        cx,
    ))
}
