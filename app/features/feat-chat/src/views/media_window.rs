//! The media panel (UI-98): the files posted in the main pane's channel, in
//! a pop-out. Pictures and videos stand in a grid, the other files in a list,
//! both under their months; a search, who posted them, the order and a rail of
//! months narrow them down. A press on one shows its message. The files of
//! blocked people are left out, and the header says how many (UI-190).
//!
//! What it shows is that of J3vb/OwnCord (AGPL-3.0):
//! `Client/src/features/messaging/{ChannelMediaGallery,channelMediaView}.ts`.

use std::collections::HashSet;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    AnyElement, App, Context, Entity, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, Task, WeakEntity, Window, div, px,
};
use owncord_client::channel_media::{ChannelMediaItem, MediaKind, MediaOrder};
use owncord_client::my_uploads::StorageUsage;
use owncord_client::types::{ChannelId, MessageId, SessionId, UserId, WindowKey};
use owncord_client::uploads::is_spoiler_name;
use owncord_services::Pictures;
use owncord_ui::scroll_bar::{Bar, barred_list};
use owncord_ui::{
    Button, ButtonKind, FieldEvent, Key, RowFocus, Text, TextField, Theme, VirtualRows, pressable,
};
use owncord_viewmodel::media_pages::{MediaFoot, MediaPages, MediaRow, month_label};
use owncord_viewmodel::{SettingsTab, ShownAgain, ViewModels, files};

use super::media_keys::FileKeys;
use super::popout::WIDTH;
use super::shell::ServerShell;
use crate::ChatActions;

mod header;
mod items;
mod months;
mod opening;
mod posted_by;

pub(crate) use opening::media_popout;

use items::file_name;
use months::RAIL;
use posted_by::{Picked, PostedBy};

/// Quiet time after the last typed letter before the names are searched.
pub const SEARCH_DELAY: Duration = Duration::from_millis(300);

/// Room at the left of the files and at their right, px.
const PAD: (f32, f32) = (16., 8.);
/// Between two pictures.
const GAP: f32 = 4.;
/// The least width of a picture.
const TILE_LEAST: f32 = 96.;
/// The next page is read when a row this near the end is drawn.
const AHEAD: usize = 4;

/// The files of one channel, while they are shown.
pub(crate) struct MediaWindow {
    models: Entity<ViewModels>,
    chat: Rc<dyn ChatActions>,
    shell: WeakEntity<ServerShell>,
    session: SessionId,
    channel: ChannelId,
    pub(super) pages: MediaPages,
    /// The blocked people whose files show all the same.
    shown_again: ShownAgain,
    columns: usize,
    /// The side of a picture, px.
    tile: f32,
    pub(super) rows: Rc<[MediaRow]>,
    pub(super) drawn: VirtualRows<MediaRow>,
    pub(super) keys: FileKeys,
    month_keys: RowFocus,
    /// The spoilers uncovered, by file.
    uncovered: HashSet<String>,
    from: Entity<PostedBy>,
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
        let from = PostedBy::new(models.clone(), session, window, cx);
        let blocks = models.read(cx).blocks.clone();
        let mut subscriptions = vec![
            cx.subscribe(&from, |this, _, Picked(user), cx| this.set_from(*user, cx)),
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
            cx.observe(&blocks, |this, blocks, cx| {
                this.shown_again.follow(blocks.read(cx), this.session);
                this.leave_out(cx);
            }),
        ];
        if let Some(tick) = Pictures::tick(cx) {
            subscriptions.push(cx.observe(&tick, |_, _, cx| cx.notify()));
        }
        let mut pages = MediaPages::new(models.read(cx).tz());
        pages.leave_out(blocks.read(cx).users(session).to_vec());
        let mut this = Self {
            models,
            chat,
            shell,
            session,
            channel,
            pages,
            shown_again: ShownAgain::default(),
            columns: 4,
            tile: TILE_LEAST,
            rows: Rc::default(),
            drawn: VirtualRows::new(),
            keys: FileKeys::new(cx),
            month_keys: RowFocus::default(),
            uncovered: HashSet::new(),
            from,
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
    pub fn names(&self) -> Vec<String> {
        let items = self.pages.items().iter();
        items
            .map(|i| file_name(&i.attachment).to_string())
            .collect()
    }

    /// Takes the rows as they are now, also of a list that starts over.
    fn redraw(&mut self, cx: &mut Context<Self>) {
        self.rows = (self.pages)
            .rows(self.models.read(cx).tz(), self.columns)
            .into();
        self.drawn.sync(self.rows.to_vec());
        // No row is drawn that would ask for the next page.
        if self.rows.is_empty() && self.pages.wants_more() {
            self.read(cx);
        }
        cx.notify();
    }

    /// Leaves out the files of blocked people, as the list of them is now.
    fn leave_out(&mut self, cx: &mut Context<Self>) {
        let blocks = self.models.read(cx).blocks.read(cx);
        let people = self.shown_again.left_out(blocks, self.session);
        self.pages.leave_out(people);
        self.redraw(cx);
    }

    fn show_blocked(&mut self, cx: &mut Context<Self>) {
        let blocks = self.models.read(cx).blocks.read(cx);
        self.shown_again.show(blocks, self.session);
        self.leave_out(cx);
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

    /// Closes the panel once this update is done with it.
    fn close(&self, cx: &mut Context<Self>) {
        let shell = self.shell.clone();
        cx.defer(move |cx| {
            shell.update(cx, |s, cx| s.close_popout(cx)).ok();
        });
    }

    /// Whether the list of people is open over the panel.
    pub(crate) fn choosing(&self, cx: &App) -> bool {
        self.from.read(cx).choosing()
    }

    fn covered(&self, item: &ChannelMediaItem) -> bool {
        let a = &item.attachment;
        self.pages.query().kind == MediaKind::Media
            && is_spoiler_name(&a.filename)
            && !self.uncovered.contains(&a.id)
    }

    /// What `user` is called now; `None` for somebody who left.
    fn name_of(&self, user: UserId, cx: &App) -> Option<SharedString> {
        let members = self.models.read(cx).shown_members().read(cx);
        let here = members.session() == Some(self.session);
        let member = members.member(user).filter(|_| here)?;
        Some(Arc::clone(&member.name).into())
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
                .px(px(PAD.0))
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
        let row = div().w_full().pl(px(PAD.0)).pr(px(PAD.1));
        match self.rows.get(ix) {
            Some(MediaRow::Month(month, _)) => row
                .pt(px(8.))
                .pb(px(6.))
                .text_size(t.text.sm)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.colors.header_secondary)
                .child(month_label(month, false).unwrap_or_default())
                .into_any_element(),
            Some(&MediaRow::Items(from, to)) => {
                let items = self.pages.items().get(from..to).unwrap_or_default();
                if self.pages.query().kind == MediaKind::Files {
                    let files = (from..).zip(items).map(|(n, i)| {
                        let row = self.ringed(self.file(i, cx), n, window, cx);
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
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let view = window.viewport_size();
        let gap = Theme::of(cx).layout.frame_gap;
        let width = f32::from(px(WIDTH).min(view.width - gap * 2.));
        let (columns, tile) = grid_in(width);
        self.tile = tile;
        if self.columns != columns {
            self.columns = columns;
            self.redraw(cx);
        }
        let me = cx.entity();
        let rows = (!self.rows.is_empty()).then(|| {
            let rows = (self.drawn)
                .element(move |ix, window, cx| me.update(cx, |this, cx| this.row(ix, window, cx)));
            div()
                .track_focus(&self.keys.focus)
                .on_key_down(cx.listener(Self::file_key))
                .flex_1()
                .min_h_0()
                .child(barred_list(rows, &self.drawn.list(), Bar::Page))
        });
        let files = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .children(rows)
            .children(self.foot(cx));
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(self.heading(cx))
            .child(self.tabs(cx))
            .child(self.toolbar(cx))
            .children(self.storage_line(cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .child(files)
                    .children(self.month_rail(cx)),
            )
    }
}

/// Pictures in a row of a panel of `width`, and the side of one.
fn grid_in(width: f32) -> (usize, f32) {
    let room = width - RAIL - PAD.0 - PAD.1;
    let columns = (((room + GAP) / (TILE_LEAST + GAP)) as usize).max(1);
    (columns, (room + GAP) / columns as f32 - GAP)
}

#[cfg(test)]
mod tests {
    use super::items::facts;
    use super::*;
    use owncord_client::types::Attachment;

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
    fn the_grid_has_four_columns_and_fewer_in_a_narrow_panel() {
        assert_eq!(grid_in(560.).0, 4);
        assert_eq!(grid_in(400.).0, 3);
        assert_eq!(grid_in(150.).0, 1);
        for width in [560., 400., 320.] {
            let (columns, tile) = grid_in(width);
            assert!(tile >= TILE_LEAST);
            let used = columns as f32 * (tile + GAP) - GAP + RAIL + PAD.0 + PAD.1;
            assert!((used - width).abs() < 0.1);
        }
    }
}
