//! The thread panel (UI-31): a thread opens in the right panel while the
//! channel stays readable. A header with the thread's name, Follow and
//! close; the starter message and the reply count; the thread's own
//! message list and composer. The starter message in the channel carries a
//! chip that opens it: "<name> · N replies · last 5m ago".

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, App, AppContext as _, Context, ElementId, Entity, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, WeakEntity, Window, div,
    prelude::FluentBuilder as _, px,
};
use owncord_client::types::{
    ChannelId, MessageRow, SavedDraft, SessionId, ThreadAction, ThreadRow, WindowKey,
    message_too_long,
};
use owncord_ui::components::Avatar;
use owncord_ui::kit::{ButtonKind, IconName, icon};
use owncord_ui::message_row::RowLook;
use owncord_ui::{
    Button, ComposerEditor, ComposerEvent, Key, MessageList, MessageListEvent, Text, Theme,
    UserText,
};
use owncord_viewmodel::{Date, Draft, DraftKey, ViewModels, now_unix, parse_rfc3339};

use super::messages::{Names, Revealed, RowContext, row_renderer};
use super::own_typing::OwnTyping;
use super::posting::PostingGate;
use super::rich::relative_text;
use super::shell::ServerShell;
use super::upload_tray::{FileSend, Pane, UploadTray};
use crate::ChatActions;

/// The panel's width.
const PANEL_WIDTH: f32 = 380.;

/// The thread shown.
struct OpenThread {
    session: SessionId,
    thread: ChannelId,
    list: Entity<MessageList>,
    _events: Subscription,
    _media: Vec<Subscription>,
}

/// The right panel's thread view.
pub struct ThreadPanel {
    models: Entity<ViewModels>,
    chat: Rc<dyn ChatActions>,
    shell: WeakEntity<ServerShell>,
    composer: ComposerEditor,
    own_typing: OwnTyping,
    /// Its box with its files (UI-23).
    tray: Entity<UploadTray>,
    posting: PostingGate,
    open: Option<OpenThread>,
    today: Rc<Cell<Date>>,
    names: Names,
    _subs: Vec<Subscription>,
}

impl ThreadPanel {
    pub(crate) fn new(
        models: Entity<ViewModels>,
        chat: Rc<dyn ChatActions>,
        shell: WeakEntity<ServerShell>,
        today: Rc<Cell<Date>>,
        names: Names,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let composer = ComposerEditor::new(
            Text::new(Key::ThreadPlaceholder).arg("name", ""),
            window,
            cx,
        );
        let m = models.read(cx);
        let (navigator, threads, members, tree, times) = (
            m.navigator.clone(),
            m.threads.clone(),
            m.members.clone(),
            m.tree.clone(),
            m.times.clone(),
        );
        let subs = vec![
            composer.subscribe(window, cx, |this, ev, window, cx| match ev {
                ComposerEvent::Submit => this.send(window, cx),
                ComposerEvent::Changed => this.composer_changed(cx),
            }),
            cx.observe_in(&navigator, window, |this, _, window, cx| {
                this.sync(window, cx)
            }),
            cx.observe_in(&threads, window, |this, _, window, cx| {
                this.drop_deleted(cx);
                this.update_placeholder(window, cx);
                cx.notify();
            }),
            cx.observe_in(&members, window, |this, _, window, cx| {
                this.names_moved(cx);
                this.update_placeholder(window, cx);
            }),
            cx.observe_in(&tree, window, |this, _, window, cx| {
                this.names_moved(cx);
                this.update_placeholder(window, cx);
            }),
            cx.observe_in(&times, window, |this, _, window, cx| {
                this.names_moved(cx);
                this.update_placeholder(window, cx);
            }),
        ];
        let tray = {
            let (models, composer) = (models.clone(), composer.clone());
            cx.new(|cx| UploadTray::new(models, composer, Pane::Thread, window, cx))
        };
        Self {
            models,
            tray,
            chat,
            shell,
            composer,
            own_typing: OwnTyping::default(),
            posting: PostingGate::default(),
            open: None,
            today,
            names,
            _subs: subs,
        }
    }

    /// The thread shown (tests).
    pub fn thread(&self) -> Option<ChannelId> {
        self.open.as_ref().map(|o| o.thread)
    }

    /// The composer (tests).
    pub fn composer(&self) -> &ComposerEditor {
        &self.composer
    }

    /// The thread's files (tests).
    pub fn tray(&self) -> &Entity<UploadTray> {
        &self.tray
    }

    fn row(&self, cx: &App) -> Option<Arc<ThreadRow>> {
        let open = self.open.as_ref()?;
        self.models
            .read(cx)
            .threads
            .read(cx)
            .get(open.session, open.thread)
            .cloned()
    }

    /// Follows the navigator: shows its thread, or nothing.
    fn sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let nav = self.models.read(cx).navigator.read(cx);
        let target = nav.session().zip(nav.thread_panel());
        if target != self.open.as_ref().map(|o| (o.session, o.thread)) {
            self.show(target, window, cx);
            cx.notify();
        }
    }

    /// A thread deleted while shown closes the panel.
    fn drop_deleted(&mut self, cx: &mut Context<Self>) {
        if self.open.is_some() && self.row(cx).is_none() {
            let navigator = self.models.read(cx).navigator.clone();
            navigator.update(cx, |n, cx| {
                if n.close_thread() {
                    cx.notify();
                }
            });
        }
    }

    /// Measures the rows again when a name they may show changed, or how
    /// times are written.
    fn names_moved(&mut self, cx: &mut Context<Self>) {
        if let Some(open) = &self.open {
            open.list.update(cx, MessageList::remeasure_all);
        }
        cx.notify();
    }

    fn park_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = self.open.take() else {
            return;
        };
        self.composer.end_composition(window, cx);
        let text = self.composer.value(cx).to_string();
        let key = DraftKey {
            session: open.session,
            channel: open.thread,
        };
        let drafts = self.models.read(cx).drafts.clone();
        drafts.update(cx, |d, _| d.set(key, text.into()));
        self.composer.set_value("", window, cx);
        self.own_typing.put("");
        self.tray.update(cx, |t, cx| t.show(None, window, cx));
    }

    /// The composer's text changed. An edit by the viewer is kept as the
    /// draft and tells the others the viewer types.
    fn composer_changed(&mut self, cx: &mut Context<Self>) {
        let text = self.composer.value(cx);
        if self.own_typing.edited(&text)
            && let Some(open) = &self.open
        {
            let (session, channel) = (open.session, open.thread);
            if !text.is_empty() {
                self.chat.typing(session, channel, cx);
            }
            let draft = Draft::from(text.to_string()).into();
            self.chat.keep_draft(session, channel, draft, cx);
        }
    }

    fn show(
        &mut self,
        target: Option<(SessionId, ChannelId)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let had_focus = self.composer.is_focused(window, cx);
        self.park_draft(window, cx);
        let Some((session, thread)) = target else {
            if had_focus {
                // Closed with the focus in it: the main composer takes it.
                let shell = self.shell.clone();
                window.defer(cx, move |window, cx| {
                    drop(shell.update(cx, |s, cx| s.focus_composer(window, cx)));
                });
            }
            return;
        };
        let entity = self
            .models
            .update(cx, |m, cx| m.window(WindowKey(thread), cx));
        let look: Rc<Cell<RowLook>> = Rc::default();
        let render_row = row_renderer(RowContext {
            today: Rc::clone(&self.today),
            models: self.models.clone(),
            shell: self.shell.clone(),
            revealed: Revealed::default(),
            names: Rc::clone(&self.names),
            session,
            look: Rc::clone(&look),
            window: entity.clone(),
        });
        let padding = Theme::of(cx).space.s3;
        let list = cx.new(|cx| {
            let mut l = MessageList::new(entity.clone(), render_row, cx);
            l.follow_density(look, false, cx);
            l.set_bottom_padding(padding, cx);
            l
        });
        let events = cx.subscribe(&list, move |this, _, ev: &MessageListEvent, cx| {
            let w = WindowKey(thread);
            match *ev {
                MessageListEvent::NeedOlder => this.chat.load_older(session, w, cx),
                MessageListEvent::NeedNewer => this.chat.load_newer(session, w, cx),
                MessageListEvent::AtLiveEdge => this.chat.release_history(session, w, cx),
                // Jumps open in the main pane.
                MessageListEvent::AtBottom(_) | MessageListEvent::Jumped { .. } => {}
            }
        });
        let redraw = list.downgrade();
        let mut media = Vec::new();
        if let Some(tick) = crate::Pictures::tick(cx) {
            let redraw = redraw.clone();
            media.push(cx.observe(&tick, move |_, _, cx| {
                drop(redraw.update(cx, |_, cx| cx.notify()));
            }));
        }
        if let Some(jobs) = crate::Downloads::jobs(cx) {
            let redraw = redraw.clone();
            media.push(cx.observe(&jobs, move |_, _, cx| {
                drop(redraw.update(cx, |_, cx| cx.notify()));
            }));
        }
        if let Some(player) = crate::Clips::player(cx) {
            media.push(cx.observe(&player, move |_, _, cx| {
                drop(redraw.update(cx, |_, cx| cx.notify()));
            }));
        }
        media.extend(crate::uploads::follow_rows(&list, cx));
        self.open = Some(OpenThread {
            session,
            thread,
            list,
            _events: events,
            _media: media,
        });
        let drafts = self.models.read(cx).drafts.clone();
        let key = DraftKey {
            session,
            channel: thread,
        };
        let draft = drafts.update(cx, |d, _| d.take(key));
        self.tray.update(cx, |t, cx| t.show(Some(key), window, cx));
        if !draft.text.is_empty() {
            self.composer.insert(&draft.text, window, cx);
            self.own_typing.put(&draft.text);
        }
        self.update_placeholder(window, cx);
        self.composer.focus(window, cx);
    }

    /// "Message <thread>".
    fn update_placeholder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let target = self.open.as_ref().map(|o| (o.session, o.thread));
        let reason = self.posting.refresh(
            &self.models,
            target,
            &self.composer,
            Self::update_placeholder,
            window,
            cx,
        );
        if let Some(reason) = reason {
            self.composer.set_placeholder(reason, window, cx);
            return;
        }
        let Some(row) = self.row(cx) else {
            return;
        };
        let text = Text::new(Key::ThreadPlaceholder).arg("name", row.name.to_string());
        self.tray
            .update(cx, |t, cx| t.set_placeholder(text, window, cx));
    }

    /// Sends the composer's text to the thread (Enter).
    pub(crate) fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.composer.is_composing(cx) {
            self.composer.end_composition(window, cx);
            return;
        }
        let Some(open) = self.open.as_ref() else {
            return;
        };
        if self.posting.locked() {
            return;
        }
        let text = self.composer.value(cx).to_string();
        let (session, thread) = (open.session, open.thread);
        if message_too_long(&text) {
            return;
        }
        let files = self
            .tray
            .update(cx, |t, cx| t.send(&text, None, window, cx));
        let sent = match files {
            FileSend::Sent => true,
            FileSend::NoFiles if !text.trim().is_empty() => {
                self.chat.send_message(session, thread, text, cx).is_ok()
            }
            FileSend::NoFiles | FileSend::Kept => false,
        };
        if sent {
            self.composer.set_value("", window, cx);
            self.own_typing.put("");
            self.chat
                .keep_draft(session, thread, SavedDraft::default(), cx);
        }
    }

    /// Follows or unfollows the thread (the header's button).
    pub(crate) fn toggle_follow(&mut self, cx: &mut Context<Self>) {
        let (Some(open), Some(row)) = (self.open.as_ref(), self.row(cx)) else {
            return;
        };
        let follow = row.following != Some(true);
        let task = self.chat.thread_action(
            open.session,
            ThreadAction::Follow {
                thread: open.thread,
                follow,
            },
            cx,
        );
        task.detach();
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        let navigator = self.models.read(cx).navigator.clone();
        navigator.update(cx, |n, cx| {
            if n.close_thread() {
                cx.notify();
            }
        });
    }
}

/// The reply count: "1 reply", "12 replies".
fn replies(n: u32) -> SharedString {
    if n == 1 {
        Text::new(Key::ThreadReplyOne).resolve()
    } else {
        Text::new(Key::ThreadReplies)
            .arg("n", n.to_string())
            .resolve()
    }
}

/// The starter message above the replies, then their count.
fn starter_view(models: &Entity<ViewModels>, thread: Option<&ThreadRow>, cx: &App) -> AnyElement {
    let t = *Theme::of(cx);
    let c = t.colors;
    let Some(thread) = thread else {
        return div().into_any_element();
    };
    let m = models.read(cx);
    let starter: Option<Arc<MessageRow>> = thread.starter.and_then(|id| {
        m.open_window(WindowKey(thread.parent))
            .and_then(|w| w.read(cx).row_by_id(id).map(|r| Arc::clone(&r.row)))
    });
    div()
        .debug_selector(|| "thread-start".into())
        .flex()
        .flex_col()
        .gap(t.space.s2)
        .flex_none()
        .px(t.space.s4)
        .py(t.space.s3)
        .when_some(starter, |d, row| {
            d.child(
                div()
                    .debug_selector(|| "thread-starter".into())
                    .flex()
                    .gap(t.space.s3)
                    .child(Avatar::new(row.author_name.to_string(), px(40.)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(c.header_primary)
                                    .child(UserText::new(row.author_name.to_string()).0),
                            )
                            .child(
                                div()
                                    .text_color(c.text_normal)
                                    .line_clamp(4)
                                    .child(UserText::new(row.content.to_string()).0),
                            ),
                    ),
            )
        })
        .child(
            div()
                .debug_selector(|| "thread-count".into())
                .pt(t.space.s2)
                .border_t_1()
                .border_color(c.border)
                .text_size(t.text.sm)
                .text_color(c.text_muted)
                .child(replies(thread.message_count)),
        )
        .into_any_element()
}

impl Render for ThreadPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let Some(open) = self.open.as_ref() else {
            return div().into_any_element();
        };
        let row = self.row(cx);
        let name = row.as_ref().map(|r| r.name.to_string()).unwrap_or_default();
        let following = row.as_ref().is_some_and(|r| r.following == Some(true));
        let me = cx.entity().downgrade();
        let follow = {
            let me = me.clone();
            let label = if following {
                Key::ThreadFollowing
            } else {
                Key::ThreadFollow
            };
            div().debug_selector(|| "thread-follow".into()).child(
                Button::new("thread-follow", ButtonKind::Secondary, Text::new(label))
                    .small()
                    .on_click(move |_, cx| {
                        drop(me.update(cx, |p, cx| p.toggle_follow(cx)));
                    }),
            )
        };
        let close = div().debug_selector(|| "thread-close".into()).child(
            Button::icon("thread-close", IconName::X, Text::new(Key::ThreadClose))
                .small()
                .on_click(move |_, cx| {
                    drop(me.update(cx, |p, cx| p.close(cx)));
                }),
        );
        div()
            .id("thread-panel")
            .debug_selector(|| "thread-panel".into())
            .relative()
            .w(px(PANEL_WIDTH))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .rounded(t.radius.lg)
            .bg(c.bg_primary)
            .border_1()
            .border_color(c.border)
            .overflow_hidden()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(t.space.s2)
                    .h(t.layout.header_height)
                    .flex_none()
                    .px(t.space.s4)
                    .border_b_1()
                    .border_color(c.border)
                    .child(icon(IconName::MessageSquare).text_color(c.text_muted))
                    .child(
                        div()
                            .debug_selector(|| "thread-title".into())
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::BOLD)
                            .text_color(c.header_primary)
                            .child(UserText::new(name).0),
                    )
                    .child(follow)
                    .child(close),
            )
            .child(starter_view(&self.models, row.as_deref(), cx))
            .child(div().flex_1().min_h_0().child(open.list.clone()))
            .child(
                div()
                    .flex_none()
                    .px(t.space.s3)
                    .pb(t.space.s3)
                    .children(self.posting.line(&self.composer, cx))
                    .child(self.tray.clone()),
            )
            .child(self.tray.read(cx).zone())
            .into_any_element()
    }
}

/// The chip under a starter message: "<name> · N replies · last 5m ago",
/// which opens the thread. `None` when the row starts no known thread.
pub(crate) fn thread_chip(
    row: &MessageRow,
    ix: usize,
    session: SessionId,
    models: &Entity<ViewModels>,
    cx: &App,
) -> Option<AnyElement> {
    let id = row.thread?;
    let thread = models.read(cx).threads.read(cx).get(session, id)?.clone();
    let t = *Theme::of(cx);
    let c = t.colors;
    let mut detail = format!(" \u{b7} {}", replies(thread.message_count));
    if let Some(unix) = thread.last_message_at.as_deref().and_then(parse_rfc3339) {
        let when = relative_text(unix, now_unix());
        detail.push_str(" \u{b7} ");
        detail.push_str(&Text::new(Key::ThreadLast).arg("when", when).resolve());
    }
    let models = models.clone();
    Some(
        div()
            .debug_selector(move || format!("thread-chip-{ix}"))
            .id(ElementId::NamedInteger("thread-chip".into(), ix as u64))
            .mt(t.space.s1)
            .px(t.space.s2)
            .py(t.space.s1)
            .flex()
            .items_center()
            .gap(t.space.s1)
            .max_w_full()
            .w_auto()
            .rounded(t.radius.md)
            .border_1()
            .border_color(c.border)
            .text_size(t.text.sm)
            .cursor_pointer()
            .hover(move |s| s.bg(c.modifier_hover))
            .child(
                icon(IconName::MessageSquare)
                    .size(px(14.))
                    .text_color(c.text_link),
            )
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(c.text_link)
                    .truncate()
                    .child(UserText::new(thread.name.to_string()).0),
            )
            .child(div().text_color(c.text_muted).child(detail))
            .child(
                icon(IconName::ChevronRight)
                    .size(px(14.))
                    .text_color(c.text_muted),
            )
            .on_click(move |_, _, cx| {
                let navigator = models.read(cx).navigator.clone();
                navigator.update(cx, |n, cx| {
                    if n.open_thread(id) {
                        cx.notify();
                    }
                });
            })
            .into_any_element(),
    )
}
