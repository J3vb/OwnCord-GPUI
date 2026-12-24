//! The Direct dock (design UI-12, D-131): the DM tabs, the "+N" menu for the
//! tabs that do not fit and the labelled Direct button with its panel, at
//! the right of the bottom bar, in the current client's order (J3vb/OwnCord
//! `Client/src/features/dmTabs/`). The popup is in `super::dm_popup`.
//!
//! The dock is a view of its own: a typing change redraws a tab's second
//! line and nothing else of the shell.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyElement, App, AppContext as _, Bounds, Context, Entity, FocusHandle,
    InteractiveElement as _, IntoElement, MouseDownEvent, ParentElement as _, Pixels, Render,
    Styled as _, Subscription, WeakEntity, Window, canvas, div, px,
};
use owncord_client::types::{ChannelId, SessionId, WindowKey};
use owncord_ui::kit::menu_focused;
use owncord_ui::{FieldEvent, Key, MessageList, Text, TextField, Theme};
use owncord_viewmodel::{Date, DirectTab, Navigator, ViewModels, now_unix};

use super::call_card::on_card;
use super::call_panel::{CallPanel, CallPlace};
use super::dm_data::{ChatLine, GAP, NARROW_BELOW, PANEL_W, chat_line, tab_right, tabs_fit};
use super::dm_popup::PopupWindow;
use super::dm_resize::{Drag, Handle, PopupSize};
use super::dm_waiting::WaitingNotice;
use super::message_actions::Shown;
use super::message_box::MessageBox;
use super::messages::{Names, TypingLine, TypingPane};
use super::rich::NameIndex;
use super::shell::ServerShell;
use super::upload_tray::{Pane, UploadTray};
use crate::ChatActions;

/// The DM tabs, the Direct button and what opens from them.
pub struct DirectDock {
    pub(super) models: Entity<ViewModels>,
    pub(super) chat: Rc<dyn ChatActions>,
    pub(super) shell: WeakEntity<ServerShell>,
    /// The popup's composer.
    pub(super) composer: owncord_ui::ComposerEditor,
    /// Its autocomplete list and reply.
    pub(super) message_box: Entity<MessageBox>,
    pub(super) posting: super::posting::PostingGate,
    pub(super) own_typing: super::own_typing::OwnTyping,
    /// Where the reader left each conversation, shared with the main pane.
    pub(super) places: super::conversation::Places,
    /// Its box with its files (UI-23).
    pub(super) tray: Entity<UploadTray>,
    /// The line above it naming who types.
    pub(super) typing: Entity<TypingLine>,
    /// Above the composer, while the other person may not have accepted.
    pub(super) waiting_notice: Entity<WaitingNotice>,
    pub(super) popup: Option<PopupWindow>,
    /// The call of its DM (UI-63).
    pub(super) call: Entity<CallPanel>,
    /// The popup's focus scope: Esc minimises while focus is inside it.
    pub(super) popup_focus: FocusHandle,
    /// The shell's `today` and names, shared with the popup's rows.
    pub(super) today: Rc<Cell<Date>>,
    pub(super) names: Names,
    /// The names fingerprint the popup's rows were measured with.
    pub(super) names_fp: u64,
    /// The dock's width at the last frame.
    width: Rc<Cell<f32>>,
    /// Where the Direct and "+N" buttons were drawn, so a click on one
    /// is not also "a click outside" of the panel it opens.
    pub(super) direct_bounds: Rc<Cell<Bounds<Pixels>>>,
    pub(super) more_bounds: Rc<Cell<Bounds<Pixels>>>,
    /// Where the tabs (with their x), the Direct panel and the "+N" menu
    /// were drawn: a press on them is not a click away from the popup. Reset
    /// each frame.
    pub(super) tab_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub(super) panel_bounds: Rc<Cell<Bounds<Pixels>>>,
    pub(super) menu_bounds: Rc<Cell<Bounds<Pixels>>>,
    /// The Chats tab's search field.
    pub(super) chat_search: TextField,
    /// The People tab's search box and chip (`true`: "All").
    pub(super) people_search: TextField,
    pub(super) people_filter: super::dm_people::PeopleFilter,
    pub(super) people_rows: owncord_ui::VirtualRows<owncord_client::types::UserId>,
    /// The Requests tab's rows' busy state and refusals, and its confirm.
    pub(super) requests_ui: super::dm_requests::RequestsUi,
    /// The popup's resize handles' focus, by [`Handle::index`].
    pub(super) resize_focus: [FocusHandle; 3],
    /// The tab row's focus: one Tab stop, and the arrow keys pick the tab.
    tabs_focus: FocusHandle,
    /// The keyboard on the rows of the Chats tab.
    pub(super) chat_rows: owncord_ui::RowFocus,
    /// The tab the keys act on; the first one until an arrow moved.
    key_tab: Option<ChannelId>,
    /// A drag of a handle, and the size it has reached so far.
    pub(super) drag: Option<Drag>,
    pub(super) live_size: Option<PopupSize>,
    /// The most room the popup had in the last frame.
    pub(super) popup_max: PopupSize,
    /// The "+N" menu is open.
    pub(super) more_open: bool,
    _subscriptions: Vec<Subscription>,
}

impl DirectDock {
    /// The dock over `models`, sending through `chat`; `today` and `names`
    /// are the shell's, so the popup's rows read as the main pane's.
    pub(crate) fn new(
        models: Entity<ViewModels>,
        chat: Rc<dyn ChatActions>,
        shell: WeakEntity<ServerShell>,
        today: Rc<Cell<Date>>,
        names: Names,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let composer = owncord_ui::ComposerEditor::new(
            Text::new(Key::ComposerPlaceholderDm).arg("name", ""),
            window,
            cx,
        );
        let message_box = {
            let (models, chat) = (models.clone(), Rc::clone(&chat));
            let (names, composer) = (Rc::clone(&names), composer.clone());
            // The popup is short: a few rows, the rest by scrolling.
            cx.new(|cx| MessageBox::new(models, chat, names, composer, px(180.), window, cx))
        };
        let chat_search = TextField::new(Text::new(Key::DmFind), false, window, cx);
        let people_search = TextField::new(Text::new(Key::DmPeopleSearch), false, window, cx);
        let m = models.read(cx);
        let (navigator, servers, direct, requests, pins, activity, members, tree, times) = (
            m.navigator.clone(),
            m.servers.clone(),
            m.direct.clone(),
            m.requests.clone(),
            m.sidebar_pins.clone(),
            m.activity.clone(),
            m.shown_members().clone(),
            m.shown_tree().clone(),
            m.times.clone(),
        );
        let levels = m.notify_levels.clone();
        let blocks = m.blocks.clone();
        let calls = m.calls.clone();
        let names_fp = NameIndex::fingerprint(m, cx);
        let subs = vec![
            composer.subscribe(window, cx, |this, ev, window, cx| match ev {
                owncord_ui::ComposerEvent::Submit => this.send(window, cx),
                owncord_ui::ComposerEvent::Changed => this.composer_changed(cx),
            }),
            cx.observe_in(&navigator, window, |this, _, window, cx| {
                this.requests_moved(cx);
                this.clear_searches(window, cx);
                this.sync(window, cx);
            }),
            cx.observe(&requests, |this, _, cx| this.requests_moved(cx)),
            cx.observe_in(&blocks, window, |this, _, window, cx| {
                this.update_placeholder(window, cx);
                cx.notify();
            }),
            // The message box and the Requests tab say when the server is
            // away.
            cx.observe_in(&servers, window, |this, _, window, cx| {
                this.update_placeholder(window, cx);
                cx.notify();
            }),
            cx.observe_in(&direct, window, |this, _, window, cx| {
                this.update_placeholder(window, cx);
                cx.notify();
            }),
            cx.observe(&activity, |_, _, cx| cx.notify()),
            cx.observe(&calls, |_, _, cx| cx.notify()),
            cx.observe(&message_box, |_, _, cx| cx.notify()),
            cx.observe(&pins, |_, _, cx| cx.notify()),
            // The muted conversations.
            cx.observe(&levels, |_, _, cx| cx.notify()),
            cx.observe_in(&members, window, |this, _, window, cx| {
                this.names_moved(cx);
                this.update_placeholder(window, cx);
            }),
            cx.observe_in(&tree, window, |this, _, window, cx| {
                this.names_moved(cx);
                this.update_placeholder(window, cx);
            }),
            chat_search.subscribe(window, cx, |_, ev, _, cx| {
                if ev == FieldEvent::Changed {
                    cx.notify();
                }
            }),
            cx.observe_in(&times, window, |this, _, window, cx| {
                this.remeasure(cx);
                this.update_placeholder(window, cx);
            }),
            people_search.subscribe(window, cx, |_, ev, _, cx| {
                if ev == FieldEvent::Changed {
                    cx.notify();
                }
            }),
        ];
        let typing = {
            let models = models.clone();
            cx.new(|cx| TypingLine::new(models, TypingPane::Dm, cx))
        };
        let waiting_notice = {
            let models = models.clone();
            cx.new(|cx| WaitingNotice::new(models, CallPlace::Popup, cx))
        };
        let call = {
            let (models, chat, shell) = (models.clone(), Rc::clone(&chat), shell.clone());
            cx.new(|cx| CallPanel::new(models, chat, shell, CallPlace::Popup, cx))
        };
        let tray = {
            let (models, message_box) = (models.clone(), message_box.clone());
            let shell = shell.clone();
            cx.new(|cx| UploadTray::new(models, &message_box, shell, Pane::Dm, window, cx))
        };
        let mut dock = Self {
            models,
            tray,
            places: Rc::default(),
            chat,
            shell,
            composer,
            message_box,
            posting: super::posting::PostingGate::default(),
            own_typing: super::own_typing::OwnTyping::default(),
            typing,
            waiting_notice,
            popup: None,
            call,
            popup_focus: cx.focus_handle(),
            today,
            names,
            names_fp,
            width: Rc::new(Cell::new(f32::INFINITY)),
            direct_bounds: Rc::default(),
            more_bounds: Rc::default(),
            tab_bounds: Rc::default(),
            panel_bounds: Rc::default(),
            menu_bounds: Rc::default(),
            chat_search,
            people_search,
            people_filter: super::dm_people::PeopleFilter::Online,
            people_rows: owncord_ui::VirtualRows::new(),
            requests_ui: super::dm_requests::RequestsUi::default(),
            resize_focus: Handle::ALL.map(|_| cx.focus_handle().tab_stop(true)),
            tabs_focus: cx.focus_handle().tab_stop(true),
            chat_rows: owncord_ui::RowFocus::default(),
            key_tab: None,
            drag: None,
            live_size: None,
            popup_max: PopupSize {
                w: f32::INFINITY,
                h: f32::INFINITY,
            },
            more_open: false,
            _subscriptions: subs,
        };
        dock.sync(window, cx);
        dock
    }

    /// Whether `window` is too narrow for tabs and the popup.
    pub(crate) fn narrow(window: &Window) -> bool {
        f32::from(window.viewport_size().width) < NARROW_BELOW
    }

    /// The popup's conversation (tests).
    pub fn popup_channel(&self) -> Option<ChannelId> {
        self.popup.as_ref().map(|p| p.channel)
    }

    /// The box a letter typed with the popup focused goes to.
    pub(super) fn typing_box(&self, window: &Window) -> Option<owncord_ui::ComposerEditor> {
        let writes = self.popup.is_some() && !self.posting.locked();
        (self.popup_focus.is_focused(window) && writes).then(|| self.composer.clone())
    }

    /// The popup's composer (tests).
    pub fn composer(&self) -> &owncord_ui::ComposerEditor {
        &self.composer
    }

    /// The popup's message box (list, reply).
    pub fn message_box(&self) -> &Entity<MessageBox> {
        &self.message_box
    }

    /// The message box and list, while the popup shows `channel`.
    pub(super) fn shown(&self, channel: ChannelId) -> Option<Shown> {
        let open = self.popup.as_ref().filter(|p| p.channel == channel)?;
        Some(Shown {
            message_box: self.message_box.clone(),
            list: open.list.clone(),
        })
    }

    /// See [`super::conversation::Conversation::forget_seen`].
    pub(super) fn forget_seen(&self, channel: ChannelId, cx: &mut App) {
        if let Some(open) = self.popup.as_ref().filter(|p| p.channel == channel) {
            open.pane.update(cx, |c, _| c.forget_seen());
        }
    }

    /// The popup's files (tests).
    pub fn tray(&self) -> &Entity<UploadTray> {
        &self.tray
    }

    /// Focuses the tab row (tests).
    pub fn focus_tabs(&self, window: &mut Window, cx: &mut App) {
        window.focus(&self.tabs_focus, cx);
    }

    /// Whether the "+N" menu is open (tests).
    pub fn more_open(&self) -> bool {
        self.more_open
    }

    /// The popup list (tests).
    pub fn popup_list(&self) -> Option<&Entity<MessageList>> {
        self.popup.as_ref().map(|p| &p.list)
    }

    /// The window of the popup's conversation (tests).
    pub fn popup_window_key(&self) -> Option<WindowKey> {
        self.popup.as_ref().map(|p| WindowKey(p.channel))
    }

    /// What `channel`'s tab shows besides its title: the second line
    /// ("typing…" or the last line) and the badge count (tests).
    pub fn tab_text(&self, channel: ChannelId, cx: &App) -> Option<(String, u32)> {
        let session = self.models.read(cx).navigator.read(cx).session()?;
        let line = self.line(session, channel, now_unix(), cx)?;
        let sub = if line.typing {
            Text::new(Key::DmTyping).resolve()
        } else {
            line.preview
        };
        Some((sub.to_string(), line.count))
    }

    pub(super) fn nav_update(
        &self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut Navigator) -> bool,
    ) {
        let navigator = self.models.read(cx).navigator.clone();
        navigator.update(cx, |n, cx| {
            if f(n) {
                cx.notify();
            }
        });
    }

    // ---- actions -------------------------------------------------------

    /// A click on the Direct button.
    pub(crate) fn toggle_direct(&mut self, cx: &mut Context<Self>) {
        self.more_open = false;
        self.nav_update(cx, |n| {
            n.toggle_direct();
            true
        });
        cx.notify();
    }

    /// The panel closed: the next look starts with the whole lists.
    fn clear_searches(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.models.read(cx).navigator.read(cx).direct_open() {
            return;
        }
        for field in [&self.chat_search, &self.people_search] {
            if !field.value(cx).is_empty() {
                field.set_value("", window, cx);
            }
        }
    }

    /// Closes the Direct panel when it is open.
    pub(crate) fn close_panel(&mut self, cx: &mut Context<Self>) {
        if self.models.read(cx).navigator.read(cx).direct_open() {
            self.toggle_direct(cx);
        }
    }

    /// A group the picker created in `session`: shown as a pick in the
    /// Direct panel is, unless the viewer is no longer on `session` (the
    /// answer of a request may come after a server switch, D-134).
    pub(crate) fn show_created(
        &mut self,
        session: SessionId,
        channel: ChannelId,
        narrow: bool,
        cx: &mut Context<Self>,
    ) {
        if self.models.read(cx).navigator.read(cx).session() == Some(session) {
            self.pick_chat(channel, narrow, cx);
        }
    }

    /// A click on a tab: shows its popup, or minimises it when shown.
    pub(crate) fn click_tab(&mut self, channel: ChannelId, cx: &mut Context<Self>) {
        self.more_open = false;
        self.nav_update(cx, |n| n.click_dm_tab(channel));
        cx.notify();
    }

    /// A tab's x.
    pub(crate) fn close_tab(&mut self, channel: ChannelId, cx: &mut Context<Self>) {
        self.nav_update(cx, |n| n.close_dm_tabs(&[channel]));
        cx.notify();
    }

    /// A key on the tab row, which shows `tabs`: the arrows, Home and End
    /// move, Enter and Space click, Delete and Backspace close; the tab that
    /// takes the closed one's place is next. Returns whether it took it.
    fn tabs_key(&mut self, key: &str, tabs: &[ChannelId], cx: &mut Context<Self>) -> bool {
        let at = self.key_tab_index(tabs);
        let Some(&tab) = tabs.get(at) else {
            return false;
        };
        let last = tabs.len() - 1;
        let to = match key {
            "left" => at.checked_sub(1).unwrap_or(last),
            "right" => {
                if at == last {
                    0
                } else {
                    at + 1
                }
            }
            "home" => 0,
            "end" => last,
            "enter" | "space" => {
                self.click_tab(tab, cx);
                return true;
            }
            "delete" | "backspace" => {
                self.key_tab = tabs.get(at + 1).or(tabs.get(at.wrapping_sub(1))).copied();
                self.close_tab(tab, cx);
                return true;
            }
            _ => return false,
        };
        self.key_tab = tabs.get(to).copied();
        cx.notify();
        true
    }

    /// The place in `tabs` the keys act on.
    fn key_tab_index(&self, tabs: &[ChannelId]) -> usize {
        self.key_tab
            .and_then(|k| tabs.iter().position(|t| *t == k))
            .unwrap_or(0)
    }

    /// A pick in the "+N" menu.
    pub(super) fn pick_hidden(&mut self, channel: ChannelId, cx: &mut Context<Self>) {
        self.more_open = false;
        self.nav_update(cx, |n| n.pick_hidden_dm_tab(channel));
        cx.notify();
    }

    /// "Close these tabs" in the "+N" menu.
    pub(super) fn close_hidden(&mut self, channels: &[ChannelId], cx: &mut Context<Self>) {
        self.more_open = false;
        self.nav_update(cx, |n| n.close_dm_tabs(channels));
        cx.notify();
    }

    /// A pick in the Direct panel: the popup, or the main chat in a window
    /// too narrow for one.
    pub(crate) fn pick_chat(&mut self, channel: ChannelId, narrow: bool, cx: &mut Context<Self>) {
        self.nav_update(cx, |n| {
            if narrow {
                let was_open = n.direct_open();
                if was_open {
                    n.toggle_direct();
                }
                n.move_dm_to_main(channel) | was_open
            } else {
                n.open_dm_popup(channel)
            }
        });
        cx.notify();
    }

    /// The popup's "Open in the main chat": the popup's text is parked
    /// first, so the main composer opens with it.
    pub(crate) fn move_to_main(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(channel) = self.popup.as_ref().map(|p| p.channel) else {
            return;
        };
        self.park_draft(window, cx);
        self.nav_update(cx, |n| n.move_dm_to_main(channel));
    }

    /// The popup's "-".
    pub(crate) fn minimise(&mut self, cx: &mut Context<Self>) {
        self.nav_update(cx, Navigator::minimise_dm);
    }

    /// The popup's x.
    pub(crate) fn close_popup(&mut self, cx: &mut Context<Self>) {
        let Some(channel) = self.popup.as_ref().map(|p| p.channel) else {
            return;
        };
        self.close_tab(channel, cx);
    }

    /// Escape: closes the "+N" menu, else the Direct panel. Returns whether
    /// it took the key.
    pub(super) fn escape_panels(&mut self, cx: &mut Context<Self>) -> bool {
        if self.more_open {
            self.more_open = false;
            cx.notify();
            return true;
        }
        let open = self.models.read(cx).navigator.read(cx).direct_open();
        if open {
            self.toggle_direct(cx);
        }
        open
    }

    /// Whether the keyboard is in the popup.
    pub(super) fn holds_focus(&self, window: &Window, cx: &App) -> bool {
        self.popup.is_some() && self.popup_focus.contains_focused(window, cx)
    }

    /// Escape: closes a panel, else minimises the popup when focus is in it.
    /// Returns whether it took the key.
    pub(crate) fn escape(&mut self, window: &Window, cx: &mut Context<Self>) -> bool {
        if self.escape_panels(cx) {
            return true;
        }
        if self.holds_focus(window, cx) {
            self.minimise(cx);
            return true;
        }
        false
    }

    /// A press outside the Direct panel closes it, unless it landed on the
    /// Direct button (whose click toggles it).
    pub(super) fn press_outside_panel(
        &mut self,
        ev: &MouseDownEvent,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if self.direct_bounds.get().contains(&ev.position)
            || on_card(ev.position, cx)
            || menu_focused(window, cx)
        {
            return;
        }
        // A Delete or Block confirm opened from the panel is over it: a press
        // on that dialog is not a click away from the panel (G-560).
        if self.request_confirm_open() || self.covered(cx) {
            return;
        }
        let open = self.models.read(cx).navigator.read(cx).direct_open();
        if open {
            self.toggle_direct(cx);
        }
    }

    /// Whether a dialog or the image viewer covers the window.
    fn covered(&self, cx: &App) -> bool {
        self.shell
            .upgrade()
            .is_some_and(|s| s.read(cx).overlay.read(cx).depth() > 0)
    }

    /// A press outside the popup minimises it (a click away, as Esc and the
    /// "-" button do), unless it landed on what shows or toggles it: its
    /// own tab, the Direct and "+N" buttons (whose clicks act on their own,
    /// G-402) and the panel and menu they open. A press on another tab
    /// minimises too, and that tab's click then shows its popup. A press on
    /// a dialog or the image viewer over the window is not a click away.
    pub(super) fn press_outside_popup(
        &mut self,
        ev: &MouseDownEvent,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let on = |b: &Rc<Cell<Bounds<Pixels>>>| b.get().contains(&ev.position);
        if self.covered(cx)
            || menu_focused(window, cx)
            || on_card(ev.position, cx)
            || self.drag.is_some()
            || self
                .tab_bounds
                .get()
                .is_some_and(|b| b.contains(&ev.position))
            || on(&self.direct_bounds)
            || on(&self.more_bounds)
            || on(&self.panel_bounds)
            || on(&self.menu_bounds)
        {
            return;
        }
        // The emoji picker of the popup's message box is over it: a press
        // there picks, and one elsewhere closes the picker only.
        let shell = self.shell.clone();
        if shell
            .read_with(cx, |s, _| s.picker_takes_press(ev.position))
            .unwrap_or(false)
        {
            return;
        }
        self.minimise(cx);
    }

    /// A press outside the "+N" menu closes it, unless it landed on its
    /// button.
    pub(super) fn press_outside_more(&mut self, ev: &MouseDownEvent, cx: &mut Context<Self>) {
        if self.more_bounds.get().contains(&ev.position) {
            return;
        }
        self.more_open = false;
        cx.notify();
    }

    // ---- data ----------------------------------------------------------

    /// `channel`'s line, `None` when it is no open DM of `session`.
    pub(super) fn line(
        &self,
        session: SessionId,
        channel: ChannelId,
        now: i64,
        cx: &App,
    ) -> Option<ChatLine> {
        let m = self.models.read(cx);
        let entry = m.direct.read(cx).entry(session, channel)?;
        Some(chat_line(m, session, entry, &self.names.borrow(), now, cx))
    }
}

impl Render for DirectDock {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *Theme::of(cx);
        let narrow = Self::narrow(window);
        let nav = self.models.read(cx).navigator.read(cx);
        let session = nav.session();
        let (open_dm, direct_open) = (nav.open_dm(), nav.direct_open());
        let tab_ids: Vec<ChannelId> = nav.dm_tabs().to_vec();
        if narrow && let Some(dm) = open_dm {
            // A window too narrow for the popup: a popup on screen folds to
            // its tab, so nothing is read in a popup nobody can see; a DM
            // opened while narrow (People's Message) goes to the main chat,
            // as a pick in the Direct panel does.
            let shown = self.popup.is_some();
            let navigator = self.models.read(cx).navigator.clone();
            cx.defer(move |cx| {
                navigator.update(cx, |n, cx| {
                    let changed = if shown {
                        n.minimise_dm()
                    } else {
                        n.move_dm_to_main(dm)
                    };
                    if changed {
                        cx.notify();
                    }
                });
            });
        }
        // Drawn again below when shown: stale bounds must not swallow a press.
        let empty = Bounds::default();
        self.tab_bounds.set(None);
        self.panel_bounds.set(empty);
        self.menu_bounds.set(empty);
        let now = now_unix();
        let fit = if narrow {
            0
        } else {
            tabs_fit(self.width.get(), tab_ids.len())
        };
        let (shown_ids, hidden_ids) = tab_ids.split_at(fit.min(tab_ids.len()));
        let (mut visible, mut hidden, mut unread) = (Vec::new(), Vec::new(), (false, 0));
        let waiting = self.waiting(cx);
        if let Some(session) = session {
            let m = self.models.read(cx);
            let counts = m.unread_counts(session, cx);
            unread = (counts.dm_unread, counts.dm_mentions);
            visible = shown_ids
                .iter()
                .filter_map(|id| self.line(session, *id, now, cx))
                .collect();
            hidden = hidden_ids
                .iter()
                .filter_map(|id| self.line(session, *id, now, cx))
                .collect();
        }
        if self.more_open && (hidden.is_empty() || narrow) {
            self.more_open = false;
        }
        let bottom = t.layout.bottom_bar_height - t.space.s2 + t.space.s1;
        let more = !narrow && !hidden.is_empty();
        let popup_right = open_dm.map(|open| {
            visible
                .iter()
                .position(|l| l.id == open)
                .map_or(0., |k| tab_right(visible.len(), more, k))
        });
        let width = Rc::clone(&self.width);
        let on_row: Vec<ChannelId> = visible.iter().map(|l| l.id).collect();
        let ring = (self.tabs_focus.is_focused(window) && window.last_input_was_keyboard())
            .then(|| self.key_tab_index(&on_row));
        let tabs: Vec<AnyElement> = visible
            .iter()
            .enumerate()
            .map(|(i, line)| {
                let shown = open_dm == Some(line.id);
                self.tab(i, line, shown, ring == Some(i), cx)
            })
            .collect();
        let tabs = (!tabs.is_empty()).then(|| {
            div()
                .id("dm-tabs")
                .track_focus(&self.tabs_focus)
                .flex_none()
                .h_full()
                .flex()
                .items_center()
                .gap(px(GAP))
                .on_key_down(cx.listener(move |this, ev: &gpui::KeyDownEvent, _, cx| {
                    let plain = !ev.keystroke.modifiers.modified();
                    if plain && this.tabs_key(&ev.keystroke.key, &on_row, cx) {
                        cx.stop_propagation();
                    }
                }))
                .children(tabs)
        });
        let more_button = more.then(|| self.more(&hidden, cx));
        let more_menu = (more && self.more_open).then(|| self.more_menu(&hidden, bottom, cx));
        let ringing = session.is_some_and(|s| {
            let calls = self.models.read(cx).calls.read(cx);
            calls.of(s).is_some_and(|c| c.incoming.is_some())
        });
        let button = session.map(|_| self.direct_button(direct_open, unread, waiting, ringing, cx));
        let panel = session.filter(|_| direct_open).map(|session| {
            let tab = self.models.read(cx).navigator.read(cx).direct_tab();
            let chats = if tab == DirectTab::Chats {
                self.chats(session, now, cx)
            } else {
                super::dm_rows::Chats::default()
            };
            let people = if tab == DirectTab::People {
                super::dm_people::people(self.models.read(cx), session, cx)
            } else {
                Vec::new()
            };
            let requests = if tab == DirectTab::Requests {
                self.request_lines(session, now, cx)
            } else {
                Vec::new()
            };
            self.panel(&chats, &people, &requests, waiting, tab, bottom, cx)
        });
        if let Some(right) = popup_right {
            self.popup_max = self.popup_room(right, window, cx);
        }
        let popup_right = popup_right.filter(|_| !narrow);
        let taken = popup_right
            .filter(|_| self.popup.is_some())
            .map_or(0., |right| right + self.popup_size_now(cx).w)
            .max(if panel.is_some() { PANEL_W } else { 0. });
        super::call_card::corner_taken(taken, cx);
        let popup = popup_right.and_then(|right| self.popup(right, bottom, window, cx));
        div()
            .id("direct-dock")
            .debug_selector(|| "direct-dock".into())
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .items_center()
            .justify_end()
            .gap(px(GAP))
            .child(
                canvas(
                    move |bounds, window, _| {
                        let w = f32::from(bounds.size.width);
                        if (width.get() - w).abs() > 0.5 {
                            width.set(w);
                            window.refresh();
                        }
                    },
                    |_, (), _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .children(tabs)
            .children(more_button)
            .children(button)
            .children(more_menu)
            .children(panel)
            .children(popup)
    }
}
