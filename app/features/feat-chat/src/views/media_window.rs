//! The media window (UI-98): the files posted in the main pane's channel, in
//! a dialog of most of the window. Pictures and videos stand in a grid, the
//! other files in a list, both under their months; a search, who posted them,
//! the order and a list of months narrow them down. A press on one shows its
//! message.
//!
//! What it shows is that of J3vb/OwnCord (AGPL-3.0):
//! `Client/src/features/messaging/{ChannelMediaGallery,channelMediaView}.ts`.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    AnyElement, AnyWindowHandle, App, AppContext as _, Context, Div, ElementId, Entity, FontWeight,
    InteractiveElement as _, IntoElement, ObjectFit, ParentElement as _, Render, SharedString,
    Stateful, StatefulInteractiveElement as _, Styled as _, StyledImage as _, Subscription, Task,
    WeakEntity, Window, div, img, list, prelude::FluentBuilder as _, px,
};
use owncord_client::channel_media::{ChannelMediaItem, MediaKind, MediaOrder};
use owncord_client::clips::voice_clip;
use owncord_client::downloads::shown_file_name;
use owncord_client::images::ImageState;
use owncord_client::my_uploads::StorageUsage;
use owncord_client::types::{Attachment, ChannelId, MessageId, SessionId, UserId, WindowKey};
use owncord_client::uploads::is_spoiler_name;
use owncord_services::Pictures;
use owncord_ui::dialog::{close_later, present};
use owncord_ui::kit::{IconName, icon, tooltip};
use owncord_ui::scroll_bar::{Bar, WithBar as _, barred_list};
use owncord_ui::{
    Button, ButtonKind, FieldEvent, Key, MenuItem, OverlayHost, RowFocus, Text, TextField, Theme,
    UserText, VirtualRows, file_icon, pressable,
};
use owncord_viewmodel::media_layout::{self, Tile};
use owncord_viewmodel::media_pages::{MediaFoot, MediaPages, MediaRow, month_label};
use owncord_viewmodel::{SettingsTab, ViewModels, files, server_date};

use super::media_keys::FileKeys;
use super::pictures::decode_box;
use super::shell::ServerShell;
use crate::ChatActions;

/// Quiet time after the last typed letter before the names are searched.
pub const SEARCH_DELAY: Duration = Duration::from_millis(300);

/// Room between the dialog and the window's edges, px.
const MARGIN: f32 = 24.;
/// The filters at the left.
const SIDE_WIDTH: f32 = 190.;
/// Room at each side of the files, and between two pictures.
const PAD: f32 = 16.;
const GAP: f32 = 6.;
/// The least width of a picture.
const TILE_LEAST: f32 = 150.;
/// The next page is read when a row this near the end is drawn.
const AHEAD: usize = 4;

/// The files of one channel, while they are shown.
pub(crate) struct MediaWindow {
    models: Entity<ViewModels>,
    chat: Rc<dyn ChatActions>,
    shell: WeakEntity<ServerShell>,
    host: WeakEntity<OverlayHost>,
    window: AnyWindowHandle,
    session: SessionId,
    channel: ChannelId,
    pub(super) pages: MediaPages,
    columns: usize,
    /// The size of a picture, px.
    tile: (f32, f32),
    pub(super) rows: Rc<[MediaRow]>,
    pub(super) drawn: VirtualRows<MediaRow>,
    pub(super) keys: FileKeys,
    month_keys: RowFocus,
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
        host: &Entity<OverlayHost>,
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
            host: host.downgrade(),
            window: window.window_handle(),
            session,
            channel,
            pages,
            columns: 5,
            tile: (TILE_LEAST, TILE_LEAST),
            rows: Rc::default(),
            drawn: VirtualRows::new(),
            keys: FileKeys::new(cx),
            month_keys: RowFocus::default(),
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
        self.rows = (self.pages)
            .rows(self.models.read(cx).tz(), self.columns)
            .into();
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
        self.keys.go_to(0);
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
    pub(super) fn press(&mut self, file: &str, message: MessageId, cx: &mut Context<Self>) {
        let mut items = self.pages.items().iter().enumerate();
        let item = items.find(|(_, i)| i.attachment.id == file);
        let covered = item.is_some_and(|(_, i)| self.covered(i));
        if let Some((n, _)) = item {
            self.keys.go_to(n);
        }
        if covered {
            self.uncovered.insert(file.to_owned());
            cx.notify();
            return;
        }
        let channel = self.channel;
        let shell = self.shell.clone();
        self.close(cx);
        cx.defer(move |cx| {
            let jump = |s: &mut ServerShell, cx: &mut Context<ServerShell>| {
                s.jump_to(channel, message, cx);
            };
            shell.update(cx, jump).ok();
        });
    }

    fn close(&self, cx: &mut Context<Self>) {
        close_later(&self.host, cx.entity_id(), self.window, cx);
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

    /// The title with the channel, and the close button.
    fn heading(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let t = *Theme::of(cx);
        let c = t.colors;
        let tree = self.models.read(cx).shown_tree().read(cx);
        let channel = tree
            .channel(self.channel)
            .filter(|_| tree.session() == Some(self.session))
            .map(|c| Text::new(Key::ThreadIn).arg("channel", c.name.to_string()));
        let me = cx.weak_entity();
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(t.space.s2)
            .h(t.layout.header_height)
            .px(px(PAD))
            .border_b_1()
            .border_color(c.border)
            .child(icon(IconName::Image).text_color(c.text_muted))
            .child(
                div()
                    .text_size(t.text.lg)
                    .font_weight(FontWeight::BOLD)
                    .text_color(c.header_primary)
                    .child(Text::new(Key::MediaTitle).resolve()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(t.text.sm)
                    .text_color(c.text_muted)
                    .children(channel.map(|n| n.resolve())),
            )
            .child(
                div().debug_selector(|| "media-panel-close".into()).child(
                    Button::icon("media-close", IconName::X, Text::new(Key::MediaClose))
                        .small()
                        .on_click(move |_, cx| {
                            me.update(cx, |this, cx| this.close(cx)).ok();
                        }),
                ),
            )
    }

    fn search_box(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let t = *Theme::of(cx);
        let c = t.colors;
        div()
            .debug_selector(|| "media-search".into())
            .flex_1()
            .min_w_0()
            .max_w(px(300.))
            .h(px(30.))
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
            )
    }

    /// The two kinds, and the search at the right.
    fn tabs(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let t = *Theme::of(cx);
        let c = t.colors;
        let tab = |kind: MediaKind, id: &'static str, label: Key| {
            let on = self.pages.query().kind == kind;
            pressable(div().id(id), cx)
                .debug_selector(move || id.into())
                .px(t.space.s3)
                .py(t.space.s2)
                .border_b_2()
                .border_color(if on { c.accent } else { c.bg_tertiary })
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
            .items_center()
            .pl(t.space.s2)
            .pr(px(PAD))
            .bg(c.bg_tertiary)
            .border_b_1()
            .border_color(c.border)
            .child(tab(MediaKind::Media, "media-tab-media", Key::MediaTabMedia))
            .child(tab(MediaKind::Files, "media-tab-files", Key::MediaTabFiles))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .justify_end()
                    .child(self.search_box(cx)),
            )
    }

    /// Who posted them, the order, and the months.
    fn side(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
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
            .full_width()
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
            .full_width()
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
        let label = |key: Key| {
            div()
                .pt(t.space.s2)
                .pb(t.space.s1)
                .text_size(t.text.xs)
                .font_weight(FontWeight::BOLD)
                .text_color(c.text_muted)
                .child(Text::new(key).resolve().to_uppercase())
        };
        div()
            .id("media-side")
            .on_key_down(cx.listener(|this, ev, window, cx| {
                if this.month_keys.on_key(ev, window, cx) {
                    cx.stop_propagation();
                }
            }))
            .flex_none()
            .w(px(SIDE_WIDTH))
            .h_full()
            .overflow_y_scroll()
            .px(t.space.s3)
            .pb(t.space.s3)
            .flex()
            .flex_col()
            .bg(c.bg_tertiary)
            .border_r_1()
            .border_color(c.border)
            .child(label(Key::MediaPostedBy))
            .child(div().debug_selector(|| "media-from".into()).child(from))
            .child(label(Key::MediaSort))
            .child(div().debug_selector(|| "media-order".into()).child(order))
            .when(!self.pages.months().is_empty(), |d| {
                d.child(label(Key::MediaMonth))
                    .children(self.month_list(cx))
            })
            .with_bar_of(self.month_keys.scroll(), Bar::List)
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
        let me = cx.weak_entity();
        let manage = move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut App| {
            me.update(cx, |this, cx| this.close(cx)).ok();
            let navigator = navigator.clone();
            cx.defer(move |cx| {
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
                .px(px(PAD))
                .pt(t.space.s3)
                .text_size(t.text.sm)
                .text_color(t.colors.text_muted)
                .child(text.resolve())
                .child(
                    pressable(div().id("media-manage"), cx)
                        .debug_selector(|| "media-manage".into())
                        .text_color(t.colors.text_link)
                        .cursor_pointer()
                        .on_click(manage)
                        .child(Text::new(Key::MediaManage).resolve()),
                ),
        )
    }

    /// The months that hold files; a press starts the list there.
    fn month_list(&self, cx: &Context<Self>) -> Vec<AnyElement> {
        let months = self.pages.months();
        let t = *Theme::of(cx);
        let c = t.colors;
        let picked = self.pages.query().month.clone();
        let mut out = Vec::new();
        let mut year = "";
        self.month_keys.begin();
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
            let key = SharedString::from(m.month.clone());
            let row = self.month_keys.row(key, cx);
            out.push(
                (row.on(div().id(("media-month", ix)), cx))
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
        self.month_keys.end(None);
        out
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
        let row = div().w_full().px(px(PAD));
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
                    let files = (from..).zip(items).map(|(n, i)| {
                        let row = self.ringed(self.file(i, &names, cx), n, window, cx);
                        row.into_any_element()
                    });
                    return row.children(files).into_any_element();
                }
                let missing = self.columns.saturating_sub(items.len());
                let scale = window.scale_factor();
                row.flex()
                    .gap(px(GAP))
                    .pb(px(GAP))
                    .children((from..).zip(items).map(|(n, i)| {
                        let tile = self.ringed(self.tile(i, scale, cx), n, window, cx);
                        tile.into_any_element()
                    }))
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
    fn tile(&self, item: &ChannelMediaItem, scale: f32, cx: &Context<Self>) -> Stateful<Div> {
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
            .h(px(self.tile.1))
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
                .child(word);
        }
        let name = UserText::new(shown_file_name(&a.filename)).0;
        let tile = tile.tooltip(tooltip(name.clone()));
        let named = |glyph: IconName| {
            [
                icon(glyph).size(px(24.)).into_any_element(),
                div()
                    .max_w_full()
                    .px(t.space.s2)
                    .truncate()
                    .child(name.clone())
                    .into_any_element(),
            ]
        };
        if !media_layout::is_picture(a) {
            let glyph = if files::is_video(a) {
                IconName::Play
            } else {
                file_icon(files::kind(a))
            };
            return tile.children(named(glyph));
        }
        let place = Tile {
            x: 0.,
            y: 0.,
            width: self.tile.0,
            height: self.tile.1,
        };
        let size = decode_box(a.width.zip(a.height), &place, true, scale);
        let previews = self.models.read(cx).picture_previews(self.session);
        let preview = media_layout::takes_preview(a, previews, size);
        match Pictures::attachment(self.session, &a.id, preview, size, cx) {
            ImageState::Ready(picture) => {
                tile.child(img(picture).size_full().object_fit(ObjectFit::Cover))
            }
            ImageState::Loading => tile.child(icon(IconName::Image).size(px(24.))),
            ImageState::Failed(_) => tile.children(named(IconName::ImageOff)),
        }
    }

    /// One file: its kind, name, size, who posted it and when.
    fn file(
        &self,
        item: &ChannelMediaItem,
        names: &HashMap<UserId, SharedString>,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let t = *Theme::of(cx);
        let c = t.colors;
        let a = &item.attachment;
        let m = self.models.read(cx);
        let who = names.get(&item.user.id).cloned();
        let who = UserText::new(who.unwrap_or_else(|| item.user.username.clone().into())).0;
        let date = server_date(&item.timestamp, m.times.read(cx), m.tz());
        let meta = facts(a, &who, date.as_deref());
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
                            .child(UserText::new(shown_file_name(&a.filename)).0),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(t.text.xs)
                            .text_color(c.text_muted)
                            .child(meta),
                    ),
            )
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

/// The window's width and height in a window of `w` by `h`: most of it, but
/// no wider than five large pictures need.
fn size_in((w, h): (f32, f32)) -> (f32, f32) {
    let width = (w * 0.8).clamp(1024., 1200.).min(w - 2. * MARGIN);
    let height = (h * 0.82).clamp(660., 880.).min(h - 2. * MARGIN);
    (width, height)
}

/// Pictures in a row of a window of `width`, and the size of one.
fn grid_in(width: f32) -> (usize, f32, f32) {
    let room = width - SIDE_WIDTH - 2. * PAD;
    let columns = (((room + GAP) / (TILE_LEAST + GAP)) as usize).clamp(1, 5);
    let tile = (room + GAP) / columns as f32 - GAP;
    (columns, tile, tile * 0.765)
}

/// The line under a file's name: a voice message's length, the size, who
/// posted it and when.
fn facts(a: &Attachment, who: &str, date: Option<&str>) -> String {
    let length = voice_clip(a).map(|clip| files::clip_time(clip.length));
    let size = files::size_text(a.size);
    let parts = [length.as_deref(), Some(&*size), Some(who), date];
    let parts: Vec<&str> = parts.into_iter().flatten().collect();
    parts.join(" \u{b7} ")
}

impl Render for MediaWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let view = window.viewport_size();
        let (width, height) = size_in((view.width.into(), view.height.into()));
        let (columns, tile_width, tile_height) = grid_in(width);
        self.tile = (tile_width, tile_height);
        if self.columns != columns {
            self.columns = columns;
            self.redraw(cx);
        }
        let me = cx.entity();
        let rows = (!self.rows.is_empty()).then(|| {
            let rows = list(self.drawn.list(), move |ix, window, cx| {
                me.update(cx, |this, cx| this.row(ix, window, cx))
            });
            div()
                .track_focus(&self.keys.focus)
                .on_key_down(cx.listener(Self::file_key))
                .flex_1()
                .min_h_0()
                .child(barred_list(rows, &self.drawn.list(), Bar::Page))
        });
        div()
            .debug_selector(|| "media-panel".into())
            .w(px(width))
            .h(px(height))
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded(t.radius.lg)
            .bg(c.bg_secondary)
            .border_1()
            .border_color(c.border_strong)
            .shadow_lg()
            .text_color(c.text_normal)
            .child(self.heading(cx))
            .child(self.tabs(cx))
            .child(
                div().flex_1().min_h_0().flex().child(self.side(cx)).child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .flex()
                        .flex_col()
                        .children(self.storage_line(cx))
                        .children(rows)
                        .children(self.foot(cx)),
                ),
            )
    }
}

impl ServerShell {
    /// Opens the media window for the channel on screen, or closes it.
    pub(crate) fn toggle_media(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.close_media(window, cx) {
            return;
        }
        let Some(place) = self.open.as_ref().map(|o| (o.session, o.channel)) else {
            return;
        };
        self.close_popout(cx);
        self.members_overlay = false;
        let parts = (self.models.clone(), Rc::clone(&self.chat), cx.weak_entity());
        let host = self.overlay.clone();
        let media = cx.new(|cx| MediaWindow::new(parts, &host, place, window, cx));
        cx.observe_release(&media, |_, _, cx| cx.notify()).detach();
        present(&host, &media, window, cx);
        media.read(cx).search.clone().focus(window, cx);
        self.media = Some(media.downgrade());
        cx.notify();
    }

    /// The media window belongs to its channel: it closes when another one
    /// (or none) is on screen.
    pub(crate) fn sync_media(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(media) = self.open_media() else {
            return;
        };
        let m = media.read(cx);
        if self.open.as_ref().map(|o| (o.session, o.channel)) != Some((m.session, m.channel)) {
            drop(media);
            self.close_media(window, cx);
        }
    }

    pub(crate) fn open_media(&self) -> Option<Entity<MediaWindow>> {
        self.media.as_ref()?.upgrade()
    }

    /// Returns whether it was open.
    fn close_media(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(media) = self.open_media() else {
            return false;
        };
        self.media = None;
        let id = media.entity_id();
        (self.overlay).update(cx, |host, cx| host.close(id, window, cx))
    }

    /// The names of the files the media window lists, `None` while it is
    /// closed (tests).
    pub fn media_names(&self, cx: &App) -> Option<Vec<String>> {
        let media = self.open_media()?;
        let names = media.read(cx).names();
        Some(names.into_iter().map(Into::into).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_voice_message_says_how_long_it_is() {
        let mut a = Attachment {
            id: "a".into(),
            filename: "voice-message.webm".into(),
            size: 2048,
            mime_type: Some("video/webm".into()),
            url: None,
            width: None,
            height: None,
            duration_ms: Some(65_000),
            waveform: Some("_wA".into()),
        };
        let size = files::size_text(2048);
        let line = facts(&a, "ada", Some("3 May"));
        assert_eq!(line, format!("1:05 \u{b7} {size} \u{b7} ada \u{b7} 3 May"));
        a.waveform = None;
        assert_eq!(facts(&a, "ada", None), format!("{size} \u{b7} ada"));
    }

    #[test]
    fn the_grid_has_five_columns_and_fewer_in_a_small_window() {
        let columns = |w, h| grid_in(size_in((w, h)).0).0;
        assert_eq!(columns(2560., 1400.), 5);
        assert_eq!(columns(1280., 720.), 5);
        assert_eq!(columns(900., 640.), 4);
        assert_eq!(columns(640., 480.), 2);
        for (w, h) in [(2560., 1400.), (1280., 720.), (640., 480.)] {
            let (width, height) = size_in((w, h));
            assert!(width < w && height < h);
            let (columns, tile, _) = grid_in(width);
            let used = columns as f32 * (tile + GAP) - GAP + SIDE_WIDTH + 2. * PAD;
            assert!((used - width).abs() < 0.1);
        }
    }
}
