//! The thread panel (UI-31): a thread opens in a column of its own between
//! the chat and the member list (UI-80), so the channel stays readable. A header with the thread's name, Follow and
//! close; the starter message and the reply count; the thread's own
//! message list and composer. The starter message in the channel carries a
//! chip that opens it: "<name> · N replies · last 5m ago".

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, App, AppContext as _, Context, ElementId, Entity, FocusHandle, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Task, WeakEntity, Window, div,
    prelude::FluentBuilder as _, px,
};
use owncord_client::downloads::shown_file_name;
use owncord_client::types::{
    ChannelId, ChannelKind, MessageId, MessageRow, SessionId, ThreadAction, ThreadRights,
    ThreadRow, WindowKey,
};
use owncord_services::Spot;
use owncord_ui::Avatar;
use owncord_ui::components::AuthorTag;
use owncord_ui::forum_tag::tag_mark;
use owncord_ui::kit::{ButtonKind, IconName, MenuItem, icon, tooltip};
use owncord_ui::message_row::RowLook;
use owncord_ui::scroll_bar::{Bar, WithBar as _};
use owncord_ui::{
    Button, ComposerEditor, ComposerEvent, ConfirmDialog, Key, MessageList, MessageListEvent,
    OverlayHost, RichAction, RichTextView, Text, Theme, UserText, pressable, relative_text,
    time_text,
};
use owncord_viewmodel::{Date, DraftKey, ViewModels, local_time, now_unix, parse_rfc3339};

use super::conversation::{Conversation, ConversationEvent, ConversationParts, NewLine, Places};
use super::message_actions::Shown;
use super::message_box::MessageBox;
use super::messages::{
    EMOJI_DECODE, Names, Revealed, RowContext, author_color, follow, row_renderer,
};
use super::opened_focus::focus_opened;
use super::own_typing::OwnTyping;
use super::posting::PostingGate;
use super::rich::{ChatResolve, physical};
use super::shell::ServerShell;
use super::thread_resize::Drag;
use super::upload_tray::{Pane, UploadTray};
use crate::ChatActions;

/// The most height the starter's text takes above the replies; a longer one
/// scrolls.
const STARTER_HEIGHT: gpui::Pixels = px(120.);

/// The thread shown.
struct OpenThread {
    session: SessionId,
    thread: ChannelId,
    list: Entity<MessageList>,
    pane: Entity<Conversation>,
    /// The starter message's revealed spoilers.
    starter_open: StarterOpen,
    _reading: Subscription,
    _events: Subscription,
    _media: Vec<Subscription>,
}

type StarterOpen = Rc<RefCell<Rc<HashSet<u32>>>>;

/// The view of the thread beside the chat.
pub struct ThreadPanel {
    pub(super) models: Entity<ViewModels>,
    chat: Rc<dyn ChatActions>,
    shell: WeakEntity<ServerShell>,
    /// The shell's dialogs.
    overlay: Entity<OverlayHost>,
    composer: ComposerEditor,
    message_box: Entity<MessageBox>,
    own_typing: OwnTyping,
    /// Its box with its files (UI-23).
    tray: Entity<UploadTray>,
    posting: PostingGate,
    open: Option<OpenThread>,
    today: Rc<Cell<Date>>,
    names: Names,
    places: Places,
    pub(super) drag: Option<Drag>,
    pub(super) resize_focus: FocusHandle,
    starter: Starter,
    _subs: Vec<Subscription>,
    /// The panel has the focus after a press on it: typing is for its box.
    focus: FocusHandle,
}

/// The starter message read on its own, while the parent's rows do not hold
/// it.
#[derive(Default)]
enum Starter {
    /// Not asked for.
    #[default]
    Unread,
    /// On its way.
    Reading { _task: Task<()> },
    /// The answer: the message, or none to be had. `offline` when there was
    /// no connection to ask over.
    Read {
        row: Option<Arc<MessageRow>>,
        offline: bool,
    },
}

/// The hide times the server takes, with their labels.
const HIDE_TIMES: [(u32, Key); 4] = [
    (60, Key::ThreadHideHour),
    (1440, Key::ThreadHideDay),
    (4320, Key::ThreadHideDays),
    (10080, Key::ThreadHideWeek),
];

impl ThreadPanel {
    pub(crate) fn new(
        models: Entity<ViewModels>,
        chat: Rc<dyn ChatActions>,
        (shell, overlay): (WeakEntity<ServerShell>, Entity<OverlayHost>),
        (today, names, places): (Rc<Cell<Date>>, Names, Places),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let composer = ComposerEditor::new(
            Text::new(Key::ThreadPlaceholder).arg("name", ""),
            window,
            cx,
        );
        let message_box = {
            let (models, chat) = (models.clone(), Rc::clone(&chat));
            let (names, composer) = (Rc::clone(&names), composer.clone());
            cx.new(|cx| MessageBox::new(models, chat, names, composer, px(320.), window, cx))
        };
        let m = models.read(cx);
        let (navigator, servers, threads, members, tree, times) = (
            m.navigator.clone(),
            m.servers.clone(),
            m.threads.clone(),
            m.shown_members().clone(),
            m.shown_tree().clone(),
            m.times.clone(),
        );
        let subs = vec![
            cx.observe_in(&servers, window, |this, _, window, cx| {
                // The connection came or went.
                this.read_starter(cx);
                this.update_placeholder(window, cx);
            }),
            composer.subscribe(window, cx, |this, ev, window, cx| match ev {
                ComposerEvent::Submit => this.send(window, cx),
                ComposerEvent::Changed => this.composer_changed(cx),
            }),
            cx.observe_in(&navigator, window, |this, _, window, cx| {
                this.sync(window, cx)
            }),
            cx.observe_in(&threads, window, |this, _, window, cx| {
                this.drop_deleted(cx);
                this.read_starter(cx);
                this.update_placeholder(window, cx);
                cx.notify();
            }),
            cx.observe(&message_box, |_, _, cx| cx.notify()),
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
            let (models, message_box) = (models.clone(), message_box.clone());
            let shell = shell.clone();
            cx.new(|cx| UploadTray::new(models, &message_box, shell, Pane::Thread, window, cx))
        };
        // A new window can open with a thread already shown (back from the
        // tray): no change would tell the panel.
        cx.defer_in(window, Self::sync);
        Self {
            models,
            tray,
            chat,
            shell,
            overlay,
            composer,
            message_box,
            own_typing: OwnTyping::default(),
            posting: PostingGate::default(),
            open: None,
            today,
            names,
            places,
            drag: None,
            resize_focus: cx.focus_handle(),
            focus: cx.focus_handle(),
            starter: Starter::default(),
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

    /// The message box (list, reply).
    pub fn message_box(&self) -> &Entity<MessageBox> {
        &self.message_box
    }

    /// The box a letter typed with the panel focused goes to.
    pub(super) fn typing_box(&self, window: &Window, cx: &App) -> Option<ComposerEditor> {
        let writes = self.open.is_some() && !self.posting.locked() && self.may_write(cx);
        (self.focus.is_focused(window) && writes).then(|| self.composer.clone())
    }

    /// Whether the panel itself has the focus.
    pub(super) fn is_focused(&self, window: &Window) -> bool {
        self.focus.is_focused(window)
    }

    /// The message box and list, while `channel` is the thread shown.
    pub(super) fn shown(&self, channel: ChannelId) -> Option<Shown> {
        let open = self.open.as_ref().filter(|o| o.thread == channel)?;
        Some(Shown {
            message_box: self.message_box.clone(),
            list: open.list.clone(),
        })
    }

    /// The thread's conversation.
    pub(super) fn pane(&self) -> Option<Entity<Conversation>> {
        self.open.as_ref().map(|o| o.pane.clone())
    }

    /// The unread bar's text now (tests).
    pub fn unread_bar_text(&self, cx: &App) -> Option<SharedString> {
        self.open.as_ref()?.pane.read(cx).bar_text(cx)
    }

    /// The message under the NEW line (tests).
    pub fn new_line(&self, cx: &App) -> Option<MessageId> {
        self.open.as_ref()?.pane.read(cx).new_line()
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
        } else if let Some(open) = &self.open {
            // The navigator may have left and come back since.
            let reading = open.pane.read(cx).reading();
            self.set_at_bottom(reading, cx);
        }
    }

    /// Reads the shown thread's starter when the parent's rows do not hold
    /// it (the thread was opened from the sidebar, or it is an old one).
    /// Asked once per showing, and again when the connection is back.
    fn read_starter(&mut self, cx: &mut Context<Self>) {
        let offline = super::offline::is_offline(&self.models, cx);
        match self.starter {
            Starter::Unread => {}
            Starter::Read { offline: true, .. } if !offline => {}
            _ => return,
        }
        let Some((session, row)) = self.open.as_ref().map(|o| o.session).zip(self.row(cx)) else {
            return;
        };
        let Some(message) = row.starter else {
            return;
        };
        let parent = row.parent;
        let window = self.models.read(cx).open_window(WindowKey(parent));
        if window.is_some_and(|w| w.read(cx).row_by_id(message).is_some()) {
            return;
        }
        let answer = self.chat.load_message(session, parent, message, cx);
        let _task = cx.spawn(async move |this, cx| {
            let row = answer.await;
            let done = this.update(cx, |p, cx| {
                let offline = row.is_none() && super::offline::is_offline(&p.models, cx);
                p.starter = Starter::Read { row, offline };
                cx.notify();
            });
            drop(done);
        });
        self.starter = Starter::Reading { _task };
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

    /// Leaves the thread: its text becomes its draft, and an edit in it is
    /// dropped.
    fn park_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(pane) = self.pane() {
            pane.update(cx, Conversation::leave);
        }
        self.message_box.update(cx, |b, cx| b.park(window, cx));
        self.own_typing.put("");
        if let Some(open) = self.open.take() {
            let shell = self.shell.clone();
            cx.defer(move |cx| {
                drop(shell.update(cx, |s, cx| s.drop_edit_in(open.thread, cx)));
            });
        }
        self.tray.update(cx, |t, cx| t.show(None, window, cx));
    }

    /// The composer's text changed. An edit by the viewer is kept as the
    /// draft and tells the others the viewer types.
    fn composer_changed(&mut self, cx: &mut Context<Self>) {
        let text = self.composer.value(cx);
        if self.message_box.read(cx).restored(&text) {
            self.own_typing.put(&text);
        }
        if self.own_typing.edited(&text)
            && let Some(open) = &self.open
        {
            let (session, channel) = (open.session, open.thread);
            if !text.is_empty() {
                self.chat.typing(session, channel, cx);
            }
            self.message_box.update(cx, |b, cx| b.keep_draft(cx));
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
        self.drag = None;
        self.starter = Starter::Unread;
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
        let line = NewLine::default();
        let look: Rc<Cell<RowLook>> = Rc::default();
        let render_row = row_renderer(RowContext {
            today: Rc::clone(&self.today),
            models: self.models.clone(),
            shell: self.shell.clone(),
            revealed: Revealed::default(),
            names: Rc::clone(&self.names),
            line: Rc::clone(&line),
            clock: super::rich::RelativeClock::default(),
            session,
            look: Rc::clone(&look),
            quotes: Default::default(),
            plans: Default::default(),
            window: entity.clone(),
            pressed_link: Rc::default(),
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
                MessageListEvent::Jumped { message, landing } => {
                    let done = this
                        .shell
                        .update(cx, |s, cx| s.jumped(thread, message, landing, cx));
                    drop(done);
                }
                // The conversation's own view follows the rest.
                _ => {}
            }
        });
        let redraw = list.downgrade();
        let mut media = Vec::new();
        if let Some(tick) = owncord_services::Pictures::tick(cx) {
            let redraw = redraw.clone();
            media.push(cx.observe(&tick, move |_, _, cx| {
                drop(redraw.update(cx, |_, cx| cx.notify()));
            }));
        }
        if let Some(jobs) = owncord_services::Downloads::jobs(cx) {
            let redraw = redraw.clone();
            media.push(cx.observe(&jobs, move |_, _, cx| {
                drop(redraw.update(cx, |_, cx| cx.notify()));
            }));
        }
        if let Some(player) = owncord_services::Clips::player(cx) {
            media.push(cx.observe(&player, move |_, _, cx| {
                drop(redraw.update(cx, |_, cx| cx.notify()));
            }));
        }
        let pane = {
            let parts = ConversationParts {
                models: self.models.clone(),
                chat: Rc::clone(&self.chat),
                session,
                channel: thread,
                list: list.clone(),
                line,
                places: Rc::clone(&self.places),
                names: Rc::clone(&self.names),
                today: Rc::clone(&self.today),
                cached: None,
            };
            cx.new(|cx| Conversation::new(parts, cx))
        };
        let reading = cx.subscribe(&pane, |this, _, ev, cx| {
            let ConversationEvent::Reading(on) = ev;
            this.set_at_bottom(*on, cx);
        });
        self.set_at_bottom(pane.read(cx).reading(), cx);
        media.extend(owncord_services::uploads::follow_rows(&list, cx));
        self.open = Some(OpenThread {
            session,
            thread,
            list,
            pane,
            starter_open: StarterOpen::default(),
            _reading: reading,
            _events: events,
            _media: media,
        });
        let key = DraftKey {
            session,
            channel: thread,
        };
        self.tray.update(cx, |t, cx| t.show(Some(key), window, cx));
        let draft = (self.message_box).update(cx, |b, cx| b.enter(session, thread, window, cx));
        self.own_typing.put(&draft);
        self.update_placeholder(window, cx);
        focus_opened(&self.composer, &self.models, &self.overlay, window, cx);
        self.read_starter(cx);
    }

    /// Whether the panel shows the newest replies: they are read then.
    fn set_at_bottom(&self, at: bool, cx: &mut Context<Self>) {
        let navigator = self.models.read(cx).navigator.clone();
        navigator.update(cx, |n, cx| {
            if n.set_thread_at_bottom(at) {
                cx.notify();
            }
        });
    }

    /// "Message <thread>".
    fn update_placeholder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let target = self.open.as_ref().map(|o| (o.session, o.thread));
        let was_locked = self.posting.locked();
        let reason = self.posting.refresh(
            &self.models,
            target,
            &self.composer,
            Self::update_placeholder,
            window,
            cx,
        );
        if let Some(reason) = reason {
            if !was_locked {
                self.message_box.update(cx, MessageBox::close_list);
            }
            self.tray
                .update(cx, |t, cx| t.set_placeholder(reason, window, cx));
            return;
        }
        let Some(row) = self.row(cx) else {
            return;
        };
        let text = if super::offline::is_offline(&self.models, cx) {
            Text::new(Key::ComposerOffline)
        } else {
            Text::new(Key::ThreadPlaceholder).arg("name", row.name.to_string())
        };
        self.tray
            .update(cx, |t, cx| t.set_placeholder(text, window, cx));
    }

    /// Sends the composer's text to the thread (Enter), where the viewer
    /// may write in it.
    pub(crate) fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.posting.locked() || !self.may_write(cx) {
            return;
        }
        let tray = self.tray.clone();
        if (self.message_box).update(cx, |b, cx| b.send(&tray, window, cx)) {
            if let Some(pane) = self.pane() {
                pane.update(cx, Conversation::show_sent);
            }
            self.own_typing.put("");
        }
    }

    /// Follows or unfollows the thread (the header's button).
    pub(crate) fn toggle_follow(&mut self, cx: &mut Context<Self>) {
        let (Some(open), Some(row)) = (self.open.as_ref(), self.row(cx)) else {
            return;
        };
        let follow = row.following != Some(true);
        let answer = self.chat.thread_action(
            open.session,
            ThreadAction::Follow {
                thread: open.thread,
                follow,
            },
            cx,
        );
        super::rename_thread::report(answer, cx);
    }

    fn rights(&self, cx: &App) -> ThreadRights {
        let (Some(open), Some(row)) = (self.open.as_ref(), self.row(cx)) else {
            return ThreadRights::default();
        };
        let m = self.models.read(cx);
        let parent = m.shown_tree().read(cx).channel(row.parent).cloned();
        row.rights(parent.as_deref(), m.servers.read(cx).user(open.session))
    }

    fn may_write(&self, cx: &App) -> bool {
        self.row(cx).is_some_and(|r| r.may_write(self.rights(cx)))
    }

    /// The header's menu: what the viewer may change about the thread.
    pub fn menu(panel: &Entity<Self>, cx: &App) -> Vec<MenuItem> {
        let p = panel.read(cx);
        let Some(row) = p.row(cx) else {
            return Vec::new();
        };
        let rights = p.rights(cx);
        let offline = super::offline::is_offline(&p.models, cx);
        let weak = panel.downgrade();
        let weak_panel = weak.clone();
        let set = |label, name, archived, locked| {
            let weak = weak.clone();
            MenuItem::new(Text::new(label), move |_, cx| {
                drop(weak.update(cx, |p, cx| p.change(archived, locked, None, cx)));
            })
            .icon(name)
            .disabled(offline)
        };
        let mut items = Vec::new();
        if rights.manage {
            let weak = weak.clone();
            items.push(
                MenuItem::new(Text::new(Key::ThreadRename), move |window, cx| {
                    drop(weak.update(cx, |p, cx| p.rename(window, cx)));
                })
                .icon(IconName::Pencil)
                .disabled(offline),
            );
            if super::post_tags::board_of(&p.models, &row, cx).is_some_and(|b| !b.tags.is_empty()) {
                let weak = weak_panel.clone();
                items.push(
                    MenuItem::new(Text::new(Key::PostEditTags), move |window, cx| {
                        drop(weak.update(cx, |p, cx| p.edit_tags(window, cx)));
                    })
                    .icon(IconName::Tag)
                    .disabled(offline),
                );
            }
            items.push(Self::hide_times(&weak_panel, row.auto_archive_minutes).disabled(offline));
            items.push(MenuItem::separator());
            let label = if row.archived {
                Key::ThreadUnarchive
            } else {
                Key::ThreadArchive
            };
            items.push(set(label, IconName::Archive, Some(!row.archived), None));
        }
        if rights.moderate {
            let (label, name) = if row.locked {
                (Key::ThreadUnlock, IconName::LockOpen)
            } else {
                (Key::ThreadLock, IconName::Lock)
            };
            items.push(set(label, name, None, Some(!row.locked)));
            items.push(MenuItem::separator());
            items.push(
                MenuItem::new(Text::new(Key::ThreadDelete), move |window, cx| {
                    drop(weak.update(cx, |p, cx| p.ask_delete(window, cx)));
                })
                .icon(IconName::Trash)
                .danger()
                .disabled(offline),
            );
        }
        items
    }

    /// The quiet times after which the thread is archived, `now` picked.
    fn hide_times(panel: &WeakEntity<Self>, now: u32) -> MenuItem {
        let items = HIDE_TIMES.into_iter().map(|(minutes, label)| {
            let panel = panel.clone();
            MenuItem::new(Text::new(label), move |_, cx| {
                drop(panel.update(cx, |p, cx| p.change(None, None, Some(minutes), cx)));
            })
            .picked(minutes == now)
        });
        MenuItem::submenu(Text::new(Key::ThreadHideAfter), items.collect()).icon(IconName::Clock)
    }

    /// Archives, locks, or takes either back, or sets the hide time.
    fn change(
        &mut self,
        archived: Option<bool>,
        locked: Option<bool>,
        auto_archive_minutes: Option<u32>,
        cx: &mut Context<Self>,
    ) {
        let Some(open) = self.open.as_ref() else {
            return;
        };
        let action = ThreadAction::Update {
            thread: open.thread,
            name: None,
            archived,
            locked,
            auto_archive_minutes,
            tags: None,
        };
        let answer = self.chat.thread_action(open.session, action, cx);
        super::rename_thread::report(answer, cx);
    }

    fn edit_tags(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(open), Some(row), Some(shell)) =
            (self.open.as_ref(), self.row(cx), self.shell.upgrade())
        else {
            return;
        };
        let session = open.session;
        shell.update(cx, |s, cx| {
            super::post_tags::PostTagsDialog::open(s, session, &row, window, cx);
        });
    }

    fn rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(open), Some(row), Some(shell)) =
            (self.open.as_ref(), self.row(cx), self.shell.upgrade())
        else {
            return;
        };
        let session = open.session;
        shell.update(cx, |s, cx| {
            let dialog =
                super::rename_thread::RenameThreadDialog::open(s, session, &row, window, cx);
            s.dialog_shows(session, row.id, dialog.entity_id());
        });
    }

    /// Asks before deleting the thread and its messages.
    fn ask_delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(open), Some(row), Some(shell)) =
            (self.open.as_ref(), self.row(cx), self.shell.upgrade())
        else {
            return;
        };
        let (chat, session, thread) = (Rc::clone(&self.chat), open.session, open.thread);
        let host = shell.read(cx).overlay.clone();
        let dialog = ConfirmDialog::ask(
            &host,
            "delete-thread",
            Text::new(Key::ThreadDeleteTitle),
            vec![Text::new(Key::ThreadDeleteBody).arg("name", row.name.to_string())],
            Text::new(Key::ThreadDeleteConfirm),
            ButtonKind::Danger,
            move |_, cx| {
                let answer = chat.thread_action(session, ThreadAction::Delete { thread }, cx);
                super::rename_thread::report(answer, cx);
            },
            window,
            cx,
        );
        shell.update(cx, |s, _| {
            s.dialog_shows(session, thread, dialog.entity_id());
        });
    }

    /// "in #general · Archived · Locked".
    fn place(&self, row: &ThreadRow, cx: &App) -> SharedString {
        let tree = self.models.read(cx).shown_tree().read(cx);
        let parent = tree.channel(row.parent).map(|c| {
            Text::new(Key::ThreadIn)
                .arg("channel", c.name.to_string())
                .resolve()
        });
        let state = [
            (row.archived, Key::ThreadArchived),
            (row.locked, Key::ThreadLocked),
        ];
        let state = state
            .into_iter()
            .filter(|(on, _)| *on)
            .map(|(_, key)| Text::new(key).resolve());
        let parts: Vec<_> = parent.into_iter().chain(state).collect();
        parts.join(" \u{b7} ").into()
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

/// The reply count: "No replies yet", "1 reply", "12 replies".
pub(super) fn replies(n: u32) -> SharedString {
    match n {
        0 => Text::new(Key::ForumNoReplies),
        1 => Text::new(Key::ThreadReplyOne),
        n => Text::new(Key::ThreadReplies).arg("n", n.to_string()),
    }
    .resolve()
}

/// The starter message above the replies, then their count.
fn starter_view(
    panel: &ThreadPanel,
    thread: Option<&ThreadRow>,
    open: &StarterOpen,
    scale: f32,
    cx: &App,
) -> AnyElement {
    let (models, names, read) = (&panel.models, &panel.names, &panel.starter);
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
    // A forum post has no starter: its first message is in the list.
    let forum = (m.shown_tree().read(cx).channel(thread.parent))
        .is_some_and(|c| c.kind == ChannelKind::Forum);
    let deleted = !forum
        && match thread.starter {
            None => true,
            Some(id) => m
                .open_window(WindowKey(thread.parent))
                .is_some_and(|w| w.read(cx).was_deleted(id)),
        };
    let starter = starter.or_else(|| match read {
        Starter::Read { row, .. } if !deleted => row.clone(),
        _ => None,
    });
    let unavailable =
        !forum && !deleted && starter.is_none() && matches!(read, Starter::Read { .. });
    let note = if deleted {
        Some(("thread-starter-deleted", Key::ThreadStarterDeleted))
    } else {
        unavailable.then_some(("thread-starter-unavailable", Key::ThreadStarterUnavailable))
    };
    div()
        .debug_selector(|| "thread-start".into())
        .flex()
        .flex_col()
        .gap(t.space.s2)
        .flex_none()
        .px(t.space.s4)
        .py(t.space.s3)
        .when_some(note, |d, (id, key)| {
            d.child(
                div()
                    .debug_selector(move || id.into())
                    .italic()
                    .text_color(c.text_muted)
                    .child(Text::new(key).resolve()),
            )
        })
        .when_some(starter, |d, row| {
            let index = Rc::clone(&names.borrow());
            let author = super::messages::author_names(&row, &index).0;
            let resolve = ChatResolve {
                index: &index,
                tz: m.tz(),
                times: m.times.read(cx),
                now: now_unix(),
                emoji: Some((cx, physical(EMOJI_DECODE, scale))),
                soonest: Cell::default(),
            };
            let text = RichTextView::new(
                ElementId::Name("thread-starter-text".into()),
                &row.rich,
                &row.mentions,
                &resolve,
            )
            .revealed(Rc::clone(&open.borrow()));
            let (open, shell, models, rich) = (
                Rc::clone(open),
                panel.shell.clone(),
                models.clone(),
                Arc::clone(&row.rich),
            );
            let text = text.on_action(move |action, window, cx| match action {
                RichAction::Spoiler(id) => {
                    Rc::make_mut(&mut open.borrow_mut()).insert(id);
                    window.refresh();
                }
                other => follow(&shell, &models, &rich, other, window, cx),
            });
            let sent = parse_rfc3339(&row.timestamp).and_then(|unix| local_time(unix, m.tz()));
            let time = sent.map(|local| {
                let label = resolve.times.time_label(local, panel.today.get());
                let full = resolve.times.full_date_time(local);
                div()
                    .id("thread-starter-time")
                    .debug_selector(|| "thread-starter-time".into())
                    .flex_none()
                    .text_size(t.text.xs)
                    .text_color(c.text_muted)
                    .tooltip(tooltip(full.into()))
                    .child(time_text(label))
            });
            let color = author_color(&row, &index, cx).unwrap_or(c.header_primary);
            let files = row.attachments.iter().map(|a| {
                div()
                    .truncate()
                    .text_size(t.text.sm)
                    .text_color(c.text_muted)
                    .child(UserText::new(shown_file_name(&a.filename)).0)
            });
            d.child(
                div()
                    .debug_selector(|| "thread-starter".into())
                    .flex()
                    .gap(t.space.s3)
                    .child(
                        Avatar::new(author.clone(), px(40.)).picture(
                            names
                                .borrow()
                                .author_picture(&row, Spot("thread-starter", 0)),
                        ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .flex()
                                    .items_baseline()
                                    .gap(t.space.s2)
                                    .child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(color)
                                            .child(UserText::new(author).0),
                                    )
                                    .children(AuthorTag::of(&row.byline, "thread-starter-tag"))
                                    .children(time),
                            )
                            .child(
                                div()
                                    .id("thread-starter-scroll")
                                    .debug_selector(|| "thread-starter-text".into())
                                    .max_h(STARTER_HEIGHT)
                                    .overflow_y_scroll()
                                    .child(
                                        div()
                                            .debug_selector(|| "thread-starter-words".into())
                                            .child(text),
                                    )
                                    .with_bar(Bar::List),
                            )
                            .children(files),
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
                .child(replies(thread.replies())),
        )
        .into_any_element()
}

impl Render for ThreadPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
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
                    .disabled(super::offline::is_offline(&self.models, cx))
                    .on_click(move |_, cx| {
                        drop(me.update(cx, |p, cx| p.toggle_follow(cx)));
                    }),
            )
        };
        let place = row
            .as_deref()
            .map(|r| self.place(r, cx))
            .unwrap_or_default();
        let panel = cx.entity();
        let rights = self.rights(cx);
        let more = (rights.manage || rights.moderate).then(|| {
            div().debug_selector(|| "thread-more".into()).child(
                Button::icon(
                    "thread-more",
                    IconName::Ellipsis,
                    Text::new(Key::ThreadMore),
                )
                .small()
                .with_menu_from(move |cx| Self::menu(&panel, cx)),
            )
        });
        let pins = {
            let shell = self.shell.clone();
            let open = shell
                .read_with(cx, |s, _| s.thread_pins_of.is_some())
                .unwrap_or_default();
            div().debug_selector(|| "thread-pins-button".into()).child(
                Button::icon(
                    "thread-pins-button",
                    IconName::Pin,
                    Text::new(Key::ThreadPins),
                )
                .small()
                .selected(open)
                .on_click(move |_, cx| {
                    drop(shell.update(cx, |s, cx| s.toggle_thread_pins(cx)));
                }),
            )
        };
        let archived = row.as_ref().is_some_and(|r| r.archived);
        let tags = (row.as_ref())
            .map_or_else(Vec::new, |r| super::post_tags::labels(&self.models, r, cx))
            .into_iter()
            .enumerate()
            .map(|(i, tag)| tag_mark(tag, &t).debug_selector(move || format!("thread-tag-{i}")));
        let writable = self.may_write(cx);
        let close = div().debug_selector(|| "thread-close".into()).child(
            Button::icon("thread-close", IconName::X, Text::new(Key::ThreadClose))
                .small()
                .on_click(move |_, cx| {
                    drop(me.update(cx, |p, cx| p.close(cx)));
                }),
        );
        // Beside a forum's list it fills the room (UI-92).
        let reading = ServerShell::fold(window) != super::shell::Fold::Narrow
            && self.models.read(cx).reads_beside(cx);
        div()
            .id("thread-panel")
            .debug_selector(|| "thread-panel".into())
            .track_focus(&self.focus)
            .relative()
            .map(|d| match reading {
                true => d.w_full(),
                false => d.w(px(self.width(window, cx))),
            })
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
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .truncate()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(c.header_primary)
                                    .child(UserText::new(name).0),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(t.space.s1)
                                    .overflow_hidden()
                                    .text_size(t.text.xs)
                                    .child(
                                        div()
                                            .debug_selector(|| "thread-place".into())
                                            .truncate()
                                            .text_color(c.text_muted)
                                            .child(place),
                                    )
                                    .children(tags),
                            ),
                    )
                    .child(follow)
                    .child(pins)
                    .children(more)
                    .child(close),
            )
            .child(starter_view(
                self,
                row.as_deref(),
                &open.starter_open,
                window.scale_factor(),
                cx,
            ))
            .child(div().flex_1().min_h_0().child(open.pane.clone()))
            .child(div().flex_none().px(t.space.s3).pb(t.space.s3).map(|d| {
                if writable {
                    d.when(archived, |d| {
                        d.child(
                            div()
                                .debug_selector(|| "thread-archived-note".into())
                                .pb(t.space.s1)
                                .text_size(t.text.xs)
                                .text_color(c.text_muted)
                                .child(Text::new(Key::ThreadComposerArchived).resolve()),
                        )
                    })
                    .child(self.message_box.clone())
                    .children(self.posting.line(&self.composer, cx))
                    .child(self.tray.clone())
                    .children(super::message_pick::hint(&self.message_box, cx))
                } else {
                    d.child(
                        div()
                            .debug_selector(|| "thread-locked".into())
                            .px(t.space.s3)
                            .py(t.space.s2)
                            .rounded(t.radius.md)
                            .bg(c.bg_secondary)
                            .text_color(c.text_muted)
                            .child(Text::new(Key::ThreadComposerLocked).resolve()),
                    )
                }
            }))
            .when(writable, |d| d.child(self.tray.read(cx).zone()))
            // Last, so it lies over the rest.
            .children((!reading).then(|| self.resize_handle(window, cx)))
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
    let mut detail = format!(" \u{b7} {}", replies(thread.replies()));
    if let Some(unix) = thread.last_message_at.as_deref().and_then(parse_rfc3339) {
        let when = relative_text(unix, now_unix());
        detail.push_str(" \u{b7} ");
        detail.push_str(&Text::new(Key::ThreadLast).arg("when", when).resolve());
    }
    let models = models.clone();
    Some(
        pressable(div().id(("thread-chip", ix)), cx)
            .debug_selector(move || format!("thread-chip-{ix}"))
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
                    .flex_none()
                    .size(px(14.))
                    .text_color(c.text_link),
            )
            .child(
                div()
                    // The name keeps its room; the counts give way first.
                    .flex_none()
                    .max_w(gpui::relative(0.65))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(c.text_link)
                    .truncate()
                    .child(UserText::new(thread.name.to_string()).0),
            )
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_color(c.text_muted)
                    .child(detail),
            )
            .when(thread.archived, |d| {
                d.child(
                    div()
                        .id(("thread-chip-archived", ix))
                        .debug_selector(move || format!("thread-chip-archived-{ix}"))
                        .flex_none()
                        .tooltip(tooltip(Text::new(Key::ThreadArchived).resolve()))
                        .child(
                            icon(IconName::Archive)
                                .size(px(14.))
                                .text_color(c.text_muted),
                        ),
                )
            })
            .child(
                icon(IconName::ChevronRight)
                    .flex_none()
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
