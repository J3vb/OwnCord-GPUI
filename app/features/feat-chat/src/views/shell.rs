//! `ServerShell`: the option-D window content for a live session.
//!
//! Regions (section 10.1): top bar; left sidebar (server header, channel
//! tree, voice panel slot); main pane (channel header, message list,
//! composer); right member list; bottom bar (user bar, DM tabs, Direct).

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    App, AppContext as _, Context, Entity, FocusHandle, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, Styled as _, Subscription, Task, WeakEntity, Window, div,
    prelude::FluentBuilder as _, px,
};
use owncord_client::types::{
    ChannelId, ChannelKind, JumpLanding, MessageAction, MessageId, ReactionAction, ReplyTo,
    SessionId, WindowKey,
};

/// How long a jumped-to message stays highlighted.
const JUMP_FLASH: Duration = Duration::from_millis(1500);
use owncord_ui::message_row::RowLook;
use owncord_ui::{
    ComposerEditor, ComposerEvent, FieldEvent, Key, MessageList, MessageListEvent, OverlayHost,
    RowFocus, Text, TextField, Theme, Toast, ToastKind,
};
use owncord_viewmodel::{
    Date, DraftKey, GonePlace, Route, Side, TabItem, TimeZone, ViewModels, today, until_tomorrow,
};

use super::cached::CachedColumn;
use super::call_card::may_join;
use super::conversation::{Conversation, ConversationEvent, ConversationParts};
use super::message_box::MessageBox;
use super::messages::{Names, Revealed};
use super::opened_focus::{focus_opened, focus_shell};
use super::own_status::OwnStatus;
use super::own_typing::OwnTyping;
use super::rich::NameIndex;
use super::search_panel::SearchMode;
use super::upload_tray::{Pane, UploadTray};
use super::voice::CallLook;
use super::voice_password::VoicePasswordDialog;
use crate::ChatActions;
use crate::actions::{SHELL_CONTEXT, ToggleMembers};

/// The open conversation of the main pane.
pub(crate) struct OpenWindow {
    pub(crate) session: SessionId,
    pub(crate) channel: ChannelId,
    pub(crate) list: Entity<MessageList>,
    /// The list with its NEW line, bar and buttons.
    pub(crate) pane: Entity<Conversation>,
    _reading: Subscription,
    _events: Subscription,
    _media: Vec<Subscription>,
}

/// How much of the layout a window width keeps (`docs/design.md` UI-10).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fold {
    /// 1280 px and wider: every panel in the layout.
    Wide,
    /// Below 1280 px: the member list opens as an overlay.
    Medium,
    /// Below 900 px: the sidebar too, behind a menu button; search is an
    /// icon until it has the focus.
    Narrow,
}

impl Fold {
    /// The fold for a window `width` px wide.
    #[must_use]
    pub fn for_width(width: f32) -> Self {
        if width >= 1280. {
            Self::Wide
        } else if width >= 900. {
            Self::Medium
        } else {
            Self::Narrow
        }
    }
}

/// The server shell.
pub struct ServerShell {
    pub(crate) models: Entity<ViewModels>,
    pub(crate) chat: Rc<dyn ChatActions>,
    pub(crate) composer: ComposerEditor,
    own_typing: OwnTyping,
    /// The "joined" rows the viewer waved at, since signing in.
    waved: HashSet<(SessionId, MessageId)>,
    /// The composer's box with its files (UI-23), its own view.
    pub(crate) tray: Entity<UploadTray>,
    pub(crate) posting: super::posting::PostingGate,
    pub(super) age_gate: super::age_gate::AgeGate,
    pub(crate) open: Option<OpenWindow>,
    pub(crate) today: Date,
    /// `today` for the row renderer, which outlives a borrow of the shell.
    pub(crate) today_cell: Rc<Cell<Date>>,
    /// The server-tab area's width at the last frame (UI-08 fitting).
    pub(crate) tabs_width: Rc<Cell<f32>>,
    /// The server tab a dragged one is over, and what a drop there does.
    pub(crate) tab_over: Option<(TabItem, Side)>,
    /// The top bar's search field and its picked result (UI-09).
    pub(crate) search: TextField,
    pub(crate) search_pick: usize,
    pub(crate) jump_list: super::search::JumpList,
    pub(crate) jump_scroll: gpui::UniformListScrollHandle,
    /// What Enter in the field does (Ctrl+K jumps, Ctrl+F searches).
    pub(crate) search_mode: super::search_panel::SearchMode,
    /// The message search results, in the right panel while open (UI-32).
    pub(crate) search_panel: Option<super::search_panel::SearchPanel>,
    /// The filter list under the field in message-search mode.
    pub(crate) search_suggest: Option<super::search_suggest::FilterList>,
    /// The words of the last Enter in that mode were too few to search.
    pub(crate) search_short: bool,
    /// Names the rows resolve, shared with the row renderer; rebuilt when
    /// its fingerprint moves.
    pub(crate) names: Names,
    /// The member list open over the chat (folded layouts).
    pub(crate) members_overlay: bool,
    /// The sidebar open over the chat (narrow layout).
    pub(crate) sidebar_overlay: bool,
    /// What the main pane showed when the lists were last looked at.
    shows: (Route, bool),
    /// Channels whose followed threads all show, past the first few.
    pub(crate) all_threads: std::collections::HashSet<ChannelId>,
    /// The user bar's status menu is open (UI-14).
    pub(crate) status_menu: bool,
    /// What the open status menu holds.
    pub(crate) own_status: OwnStatus,
    /// Dialogs over the shell (Log out).
    pub(crate) overlay: Entity<OverlayHost>,
    /// The group DM screens' state: the dialog that is open (D-133).
    pub(crate) group: super::group_dm::GroupState,
    /// The main message box's list and reply (UI-26, UI-30).
    pub(crate) message_box: Entity<MessageBox>,
    /// The message being edited in place (UI-28).
    pub(crate) editing: Option<super::message_actions::Editing>,
    /// The newest edit that was sent and where, until another edit begins
    /// or that conversation is left: only this one opens again when the
    /// server refuses it.
    pub(crate) sent_edit: Option<(u64, ChannelId)>,
    /// How many edits were sent.
    pub(crate) edits_sent: u64,
    /// The Escape being handled was an input method's (set before the
    /// field ends the composition, read by the Escape listener).
    pub(crate) escape_ends_composition: bool,
    /// The pinned messages in their pop-out (UI-29), while it is open.
    pub(crate) pins: Option<super::pins::PinsList>,
    /// The thread whose pinned messages are open, and their list (UI-76).
    pub(crate) thread_pins_of: Option<ChannelId>,
    pub(crate) thread_pins: Option<super::pins::PinsList>,
    pub(crate) pins_ticket: u64,
    pub(crate) threads: Option<super::thread_list::ThreadsOpen>,
    /// The media window, while it is open (UI-98).
    pub(crate) media: Option<WeakEntity<super::media_window::MediaWindow>>,
    pub(crate) popout_focus: FocusHandle,
    /// Where the buttons that open a pop-out were at the last frame.
    pub(crate) popout_buttons: Rc<Cell<gpui::Bounds<gpui::Pixels>>>,
    /// The open reaction picker (UI-27).
    pub(crate) reaction_picker: Option<super::reaction_picker::OpenPicker>,
    /// Where the press that last closed the picker was.
    pub(crate) picker_shut_at: Option<(
        gpui::Point<gpui::Pixels>,
        Option<super::expressions::PickerTab>,
    )>,
    /// The who-reacted reads (UI-27).
    pub(crate) reactors: super::reactors::ReactorCache,
    /// What the viewer picked in polls (UI-99).
    pub(crate) polls: super::poll_card::PollCards,
    pub(super) member_rows: super::member_rows::MemberRows,
    /// The channel sidebar and the member list, drawn only on change.
    sidebar_pane: Entity<CachedColumn>,
    pub(super) member_pane: Entity<CachedColumn>,
    /// The confirm dialog last opened.
    pub(crate) confirm: Option<gpui::WeakEntity<owncord_ui::ConfirmDialog>>,
    /// The session the open confirm dialog is about, and the one shown
    /// when it opened.
    pub(crate) confirm_about: Option<(SessionId, Option<SessionId>)>,
    /// The external-content dialog last opened (UI-21).
    pub(crate) consent: Option<gpui::WeakEntity<super::external::ConsentDialog>>,
    /// The image viewer, while it is open (UI-22).
    pub(crate) viewer: Option<gpui::WeakEntity<super::viewer::ImageViewer>>,
    pub(super) full_video: Option<super::video_full_screen::FullVideo>,
    /// The typing line, its own view: typing is the chattiest change.
    pub(crate) typing: Entity<super::messages::TypingLine>,
    /// The offline banner, its own view: its countdown ticks each second.
    pub(crate) offline: Entity<super::offline::OfflineBanner>,
    /// Counts jump flashes per channel: only the newest one's timer ends
    /// a channel's flash.
    flash_seq: HashMap<ChannelId, u64>,
    /// The DM tabs, the Direct button and the DM popup, their own view:
    /// typing in a DM redraws them and not the shell.
    pub(crate) dock: Entity<super::direct::DirectDock>,
    /// The call of the DM in the main pane (UI-63).
    pub(crate) call_panel: Entity<super::call_panel::CallPanel>,
    /// Above the composer of a DM whose other person may not have accepted.
    pub(crate) waiting_notice: Entity<super::dm_waiting::WaitingNotice>,
    /// A created thread to open once it arrives: (session, channel, starter).
    pub(crate) pending_thread: Option<(SessionId, ChannelId, owncord_client::types::MessageId)>,
    /// A search hit in a thread being read: it opens once the thread is
    /// known.
    pub(crate) pending_hit: Option<super::search_panel::ThreadHit>,
    /// The thread panel (UI-31), its own view like the DM popup.
    pub(crate) thread_panel: Entity<super::thread_panel::ThreadPanel>,
    /// The voice panel, its own view: its timer ticks each second.
    pub(crate) voice_panel: Entity<super::voice::VoicePanelView>,
    /// The Room Info block under the member list (UI-66).
    pub(crate) room_info: Entity<super::room_info::RoomInfoView>,
    /// The held call in the bottom bar of the narrow layout.
    pub(crate) voice_strip: Entity<super::voice::VoicePanelView>,
    /// The top bar's ping.
    pub(crate) ping: Entity<super::ping::PingView>,
    /// The voice channels' timers and the status line being written (UI-65).
    pub(crate) rooms: super::voice_rooms::Rooms,
    /// The channel or category being dragged (UI-111).
    pub(crate) in_air: Option<super::channel_moves::InAir>,
    /// The user bar's voice buttons as last drawn: a call status change
    /// that leaves them alone (speaking, round trip) redraws nothing here.
    voice_buttons: super::chrome::VoiceButtons,
    /// Where the reader left each conversation.
    places: super::conversation::Places,
    /// The call's parts, drawn by another feature.
    pub(crate) call: Option<super::call::CallSlots>,
    /// The views that take the chat's place, drawn by other features.
    pub(crate) contents: super::content::ContentSlots,
    /// The voice channel password dialog, while it is up (UI-59).
    voice_password: Option<WeakEntity<VoicePasswordDialog>>,
    /// The open volume menu (UI-57).
    pub(crate) volume_menu: Option<Entity<super::volume_menu::VolumeMenu>>,
    /// The clock the press budget reads (tests move it).
    clock: Rc<dyn Fn() -> std::time::Instant>,
    /// The unread revision drawn last: only a counter change redraws the
    /// shell, never a typing change.
    unread_rev: u64,
    pub(crate) focus: FocusHandle,
    /// The keyboard on the rows of the channel list.
    pub(crate) channel_rows: RowFocus,
    /// The message picked with the keyboard (UI-143).
    pub(crate) picked: Option<super::message_pick::Picked>,
    /// The same on the tabs of the servers.
    pub(crate) server_tabs: RowFocus,
    /// The same in the open pop-out.
    pub(crate) popout_rows: RowFocus,
    /// The page of a session that ended, and the certificate question of a
    /// waiting one (UI-46, UI-03).
    pub(crate) halted: super::ended::Halted,
    _subscriptions: Vec<Subscription>,
    _new_day: Task<()>,
}

impl ServerShell {
    /// The shell over `models`, sending through `chat`.
    pub fn new(
        models: Entity<ViewModels>,
        chat: Rc<dyn ChatActions>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let composer = ComposerEditor::new(
            Text::new(Key::ComposerPlaceholder).arg("channel", ""),
            window,
            cx,
        );
        let search = TextField::new(Text::new(Key::SearchJumpPlaceholder), false, window, cx);
        let own_status = OwnStatus::new(window, cx);
        let m = models.read(cx);
        let (servers, tree, members, navigator, activity, direct) = (
            m.servers.clone(),
            m.shown_tree().clone(),
            m.shown_members().clone(),
            m.navigator.clone(),
            m.activity.clone(),
            m.direct.clone(),
        );
        let blocks = m.blocks.clone();
        let pins = m.pins.clone();
        let threads = m.threads.clone();
        let (layout, levels) = (m.layout.clone(), m.notify_levels.clone());
        let sidebar_pins = m.sidebar_pins.clone();
        let forum_choices = m.forum_choices.clone();
        let tz = m.tz().clone();
        let today = today(&tz);
        let overlay = cx.new(OverlayHost::new);
        let mut subs = vec![
            composer.subscribe(window, cx, |this, ev, window, cx| match ev {
                ComposerEvent::Submit => this.send(window, cx),
                ComposerEvent::Changed => this.composer_changed(cx),
            }),
            search.subscribe(window, cx, |this, ev, window, cx| match ev {
                FieldEvent::Submit => match this.search_mode {
                    SearchMode::Jump => this.submit_jump(window, cx),
                    SearchMode::Messages => this.submit_message_search(window, cx),
                },
                FieldEvent::Changed => {
                    this.search_pick = 0;
                    this.search_short = false;
                    this.jump_scroll
                        .scroll_to_item(0, gpui::ScrollStrategy::Top);
                    this.refresh_search_suggest(window, cx);
                    cx.notify();
                }
            }),
            own_status.field.subscribe(window, cx, |this, ev, _, cx| {
                if ev == FieldEvent::Submit {
                    this.commit_custom_status(cx);
                } else {
                    cx.notify();
                }
            }),
            cx.observe_in(&navigator, window, |this, _, window, cx| {
                this.sync(window, cx);
                this.sync_halted(window, cx);
            }),
            cx.observe_in(&tree, window, |this, _, window, cx| {
                this.sync_rooms(cx);
                this.sync(window, cx);
                this.remeasure_on_new_names(cx);
            }),
            cx.observe(&pins, |this, _, cx| this.sync_pins(cx)),
            // The sidebar's pins, its folds, and its muted channels.
            cx.observe(&sidebar_pins, |_, _, cx| cx.notify()),
            cx.observe(&layout, |_, _, cx| cx.notify()),
            cx.observe(&forum_choices, |_, _, cx| cx.notify()),
            cx.observe(&levels, |_, _, cx| cx.notify()),
            cx.observe(&threads, |this, _, cx| {
                this.remeasure_thread_starters(cx);
                this.open_pending_thread(cx);
                this.open_pending_hit(cx);
            }),
            // What had the focus is gone (a closed dialog or panel): the
            // shell takes it, so its keys keep working (D-278).
            cx.on_focus_lost(window, |this, window, cx| {
                let covered = this.overlay.read(cx).depth() > 0 || this.under_settings(cx);
                if !covered && !this.regain_pick(window, cx) {
                    window.focus(&this.focus, cx);
                }
            }),
        ];
        // Fields bind Up, Escape and the page keys to their own actions,
        // which run before any key listener (G-463), so the shell looks at
        // these keys first.
        // Up in the empty composer edits the viewer's last message. An
        // Escape that ends an input method's composition is noted here,
        // because the field ends the composition before the listener runs.
        let me = cx.entity().downgrade();
        subs.push(cx.intercept_keystrokes(move |ev, window, cx| {
            let k = &ev.keystroke;
            let took = me.update(cx, |s, cx| {
                s.pick_key(k, window, cx) || s.search_typed_key(k, window, cx)
            });
            if took.unwrap_or(false) {
                cx.stop_propagation();
                return;
            }
            if k.modifiers.modified() {
                return;
            }
            // Escape puts back somebody being dragged, and nothing else.
            if k.key == "escape" && cx.stop_active_drag(window) {
                cx.stop_propagation();
                return;
            }
            let picker = me.update(cx, |s, cx| s.reaction_picker_key(&k.key, window, cx));
            if picker.unwrap_or(false) {
                cx.stop_propagation();
                return;
            }
            // The filter list under the search field takes its keys first.
            let took = me
                .update(cx, |s, cx| s.search_suggest_key(&k.key, window, cx))
                .unwrap_or(false);
            if took {
                cx.stop_propagation();
                return;
            }
            match k.key.as_str() {
                "up" => {
                    let began = me
                        .update(cx, |s, cx| s.edit_last(window, cx))
                        .unwrap_or(false);
                    if began {
                        cx.stop_propagation();
                    }
                }
                "escape" => drop(me.update(cx, |s, cx| {
                    s.escape_ends_composition = s.composing(cx);
                })),
                key @ ("pageup" | "pagedown") => {
                    let scrolled = me
                        .update(cx, |s, cx| s.scroll_key(key, window, cx))
                        .unwrap_or(false);
                    if scrolled {
                        cx.stop_propagation();
                    }
                }
                _ => {}
            }
        }));
        // The midnight timer runs on monotonic time, which stops while the
        // machine sleeps (G-035): a resume past midnight is caught when the
        // window becomes active again.
        cx.on_release(Self::stash_edit).detach();
        let handle = window.window_handle();
        cx.on_release(move |this, cx| this.end_video(handle, cx))
            .detach();
        subs.push(cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                this.refresh_today(cx);
            }
        }));
        // A DM moved to the main pane is titled by the DM list, which may
        // arrive after the pane opened.
        subs.push(cx.observe_in(&direct, window, |this, _, window, cx| {
            // A group that closed, or whose owner changed, under an open
            // dialog closes the dialog.
            this.drop_stale_group_dialog(window, cx);
            if this.open_dm_title(cx).is_some() {
                this.update_placeholder(window, cx);
                cx.notify();
            }
        }));
        subs.push(cx.observe_in(&servers, window, |this, _, window, cx| {
            this.drop_stale_confirm(window, cx);
            this.drop_stale_group_dialog(window, cx);
            this.sync_rooms(cx);
            this.update_placeholder(window, cx);
            this.sync_pins(cx);
            this.sync_halted(window, cx);
            cx.notify();
        }));
        // A dialog that closed uncovers what waited under it.
        subs.push(cx.observe_in(&overlay, window, |this, _, window, cx| {
            this.sync_halted(window, cx);
        }));
        subs.push(cx.observe(&activity, |this, activity, cx| {
            let rev = activity.read(cx).unread_rev();
            if rev != this.unread_rev {
                this.unread_rev = rev;
                cx.notify();
            }
        }));
        let offline = {
            let (models, chat) = (models.clone(), Rc::clone(&chat));
            cx.new(|cx| super::offline::OfflineBanner::new(models, chat, cx))
        };
        let typing = {
            let models = models.clone();
            cx.new(|cx| {
                super::messages::TypingLine::new(models, super::messages::TypingPane::Main, cx)
            })
        };
        let today_cell = Rc::new(Cell::new(today));
        let names = Names::default();
        let message_box = {
            let (models, chat) = (models.clone(), Rc::clone(&chat));
            let (names, composer) = (Rc::clone(&names), composer.clone());
            cx.new(|cx| MessageBox::new(models, chat, names, composer, px(320.), window, cx))
        };
        subs.push(cx.observe(&message_box, |_, _, cx| cx.notify()));
        let dock = {
            let (models, chat) = (models.clone(), Rc::clone(&chat));
            let (shell, today_cell, names) = (
                (cx.entity().downgrade(), overlay.clone()),
                Rc::clone(&today_cell),
                Rc::clone(&names),
            );
            cx.new(|cx| {
                super::direct::DirectDock::new(models, chat, shell, today_cell, names, window, cx)
            })
        };
        let places = Rc::clone(&dock.read(cx).places);
        let waiting_notice = {
            let models = models.clone();
            cx.new(|cx| {
                super::dm_waiting::WaitingNotice::new(
                    models,
                    super::call_panel::CallPlace::Main,
                    cx,
                )
            })
        };
        let call_panel = {
            let (models, chat) = (models.clone(), Rc::clone(&chat));
            let shell = cx.entity().downgrade();
            cx.new(|cx| {
                super::call_panel::CallPanel::new(
                    models,
                    chat,
                    shell,
                    super::call_panel::CallPlace::Main,
                    cx,
                )
            })
        };
        let thread_panel = {
            let (models, chat) = (models.clone(), Rc::clone(&chat));
            let shell = (cx.entity().downgrade(), overlay.clone());
            let shared = (
                Rc::clone(&today_cell),
                Rc::clone(&names),
                Rc::clone(&places),
            );
            cx.new(|cx| {
                super::thread_panel::ThreadPanel::new(models, chat, shell, shared, window, cx)
            })
        };
        let [voice_panel, voice_strip] = [CallLook::Panel, CallLook::Strip].map(|look| {
            let (models, chat) = (models.clone(), Rc::clone(&chat));
            cx.new(|cx| super::voice::VoicePanelView::new(look, models, chat, cx))
        });
        let ping = {
            let models = models.clone();
            cx.new(|cx| super::ping::PingView::new(models, cx))
        };
        let room_info = {
            let models = models.clone();
            cx.new(|cx| super::room_info::RoomInfoView::new(models, cx))
        };
        // The user bar's mic and deafen follow the user's own controls and
        // a moderator's mute or deafen; nothing else of the call shows here.
        let voice = models.read(cx).voice.clone();
        subs.push(cx.observe(&voice, |this: &mut Self, _, cx| {
            let now = this.voice_buttons(cx);
            if now != this.voice_buttons {
                this.voice_buttons = now;
                cx.notify();
            }
            this.room_of_call_changed(cx);
        }));
        subs.push(
            cx.observe_in(&voice, window, |this: &mut Self, voice, window, cx| {
                let up = this
                    .voice_password
                    .as_ref()
                    .is_some_and(|d| d.upgrade().is_some());
                if !up && voice.read(cx).password_ask().is_some() {
                    let dialog = VoicePasswordDialog::open(this, window, cx);
                    this.voice_password = Some(dialog.downgrade());
                }
            }),
        );
        let voice_buttons = super::chrome::voice_buttons(voice.read(cx));
        let unread_rev = activity.read(cx).unread_rev();
        subs.push(cx.observe_in(&blocks, window, |this, _, window, cx| {
            this.update_placeholder(window, cx);
            cx.notify();
        }));
        subs.push(
            cx.observe_global_in::<owncord_services::YouTube>(window, Self::follow_full_video),
        );
        subs.push(cx.observe_in(&members, window, |this, _, window, cx| {
            this.remeasure_on_new_names(cx);
            // The viewer's own timeout.
            this.update_placeholder(window, cx);
            cx.notify();
        }));
        let times = models.read(cx).times.clone();
        subs.push(cx.observe_in(&times, window, |this, _, window, cx| {
            // A timestamp in a message can wrap differently.
            if let Some(open) = &this.open {
                open.list.update(cx, MessageList::remeasure_all);
            }
            this.update_placeholder(window, cx);
            cx.notify();
        }));

        let tray = {
            let (models, message_box) = (models.clone(), message_box.clone());
            let shell = cx.entity().downgrade();
            cx.new(|cx| UploadTray::new(models, &message_box, shell, Pane::Main, window, cx))
        };
        let sidebar_pane = CachedColumn::new(
            &models,
            |shell, cx| super::panels::sidebar(shell, cx).into_any_element(),
            cx,
        );
        let member_pane = CachedColumn::new(&models, super::panels::member_list, cx);
        let (focus, popout_focus) = (cx.focus_handle(), cx.focus_handle());
        subs.push(super::floating::watch(&focus, window, cx));
        let member_rows = super::member_rows::MemberRows::new(window, cx);
        subs.push(
            member_rows
                .search()
                .subscribe(window, cx, |_, _, _, cx| cx.notify()),
        );
        subs.push(
            member_rows
                .search()
                .on_blur(window, cx, |shell, window, cx| {
                    if !shell.member_rows.searching(cx) {
                        shell.member_rows.close_search(window, cx);
                        cx.notify();
                    }
                }),
        );
        let halted = super::ended::Halted::new(&models, cx);
        let mut shell = Self {
            sidebar_pane,
            member_pane,
            models,
            tray,
            chat,
            message_box,
            group: super::group_dm::GroupState::default(),
            editing: None,
            sent_edit: None,
            edits_sent: 0,
            escape_ends_composition: false,
            pins: None,
            thread_pins_of: None,
            thread_pins: None,
            pins_ticket: 0,
            threads: None,
            media: None,
            popout_focus: popout_focus.clone(),
            popout_buttons: Rc::default(),
            reaction_picker: None,
            picker_shut_at: None,
            reactors: super::reactors::ReactorCache::default(),
            polls: super::poll_card::PollCards::default(),
            member_rows,
            composer,
            own_typing: OwnTyping::default(),
            waved: HashSet::new(),
            posting: super::posting::PostingGate::default(),
            age_gate: super::age_gate::AgeGate::new(cx),
            open: None,
            today,
            today_cell,
            tabs_width: Rc::new(Cell::new(f32::INFINITY)),
            tab_over: None,
            search,
            search_pick: 0,
            jump_list: super::search::JumpList::default(),
            jump_scroll: gpui::UniformListScrollHandle::new(),
            names,
            search_mode: SearchMode::Jump,
            search_panel: None,
            search_suggest: None,
            search_short: false,
            members_overlay: false,
            sidebar_overlay: false,
            shows: Default::default(),
            all_threads: std::collections::HashSet::new(),
            status_menu: false,
            own_status,
            overlay,
            confirm: None,
            consent: None,
            viewer: None,
            full_video: None,
            confirm_about: None,
            typing,
            offline,
            flash_seq: HashMap::new(),
            dock,
            call_panel,
            waiting_notice,
            thread_panel,
            pending_thread: None,
            pending_hit: None,
            voice_panel,
            room_info,
            voice_strip,
            ping,
            rooms: super::voice_rooms::Rooms::default(),
            in_air: None,
            voice_buttons,
            places,
            call: None,
            contents: super::content::ContentSlots::default(),
            voice_password: None,
            volume_menu: None,
            clock: Rc::new(std::time::Instant::now),
            unread_rev,
            channel_rows: RowFocus::within(focus.clone()),
            picked: None,
            server_tabs: RowFocus::across(),
            popout_rows: RowFocus::within(popout_focus),
            focus,
            halted,
            _subscriptions: subs,
            _new_day: Self::refresh_each_day(tz, cx),
        };
        let people = super::people::ShellPeople(cx.entity().downgrade());
        owncord_services::set_people_chat(Rc::new(people), cx);
        shell.sync_rooms(cx);
        shell.sync(window, cx);
        cx.defer_in(window, Self::sync_halted);
        shell
    }

    /// Moves `today` on at each local midnight, so "Today" and "Yesterday"
    /// labels stay right while the window stays open. One wake a day.
    fn refresh_each_day(tz: TimeZone, cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            loop {
                let wait = until_tomorrow(&tz);
                cx.background_executor().timer(wait).await;
                if this.update(cx, |s, cx| s.refresh_today(cx)).is_err() {
                    return;
                }
            }
        })
    }

    /// Measures the open list's rows again when a name they may show
    /// changed (members, roles, channels): mentions resolve to names, so a
    /// rename can rewrap a row. Presence and voice updates leave it alone.
    fn remeasure_on_new_names(&mut self, cx: &mut Context<Self>) {
        let m = self.models.read(cx);
        if NameIndex::fingerprint(m, cx) == self.names.borrow().fingerprint {
            return;
        }
        *self.names.borrow_mut() = Rc::new(NameIndex::build(m, cx));
        if let Some(open) = &self.open {
            open.list.update(cx, MessageList::remeasure_all);
        }
    }

    /// Recomputes `today` in the models' time zone; redraws when the day
    /// moved on.
    fn refresh_today(&mut self, cx: &mut Context<Self>) {
        let now = today(self.models.read(cx).tz());
        if self.today != now {
            self.today = now;
            self.today_cell.set(now);
            cx.notify();
        }
    }

    /// The channel open as a chat.
    pub fn open_channel(&self) -> Option<ChannelId> {
        self.open.as_ref().map(|o| o.channel)
    }

    /// Times the sidebar, the member list and the messages were drawn
    /// (tests).
    pub fn draws(&self, cx: &gpui::App) -> [u64; 3] {
        let list = self.open.as_ref().map(|o| o.list.read(cx).draws());
        [
            self.sidebar_pane.read(cx).draws(),
            self.member_pane.read(cx).draws(),
            list.unwrap_or_default(),
        ]
    }

    /// The typing line's text now (tests).
    pub fn typing_text(&self, cx: &gpui::App) -> Option<gpui::SharedString> {
        self.typing.read(cx).text(cx)
    }

    /// The thread panel (tests).
    pub fn thread_panel(&self) -> &Entity<super::thread_panel::ThreadPanel> {
        &self.thread_panel
    }

    /// The unread bar's text now (tests).
    pub fn unread_bar_text(&self, cx: &gpui::App) -> Option<gpui::SharedString> {
        self.open.as_ref()?.pane.read(cx).bar_text(cx)
    }

    /// The message under the NEW line (tests).
    pub fn new_line(&self, cx: &gpui::App) -> Option<MessageId> {
        self.open.as_ref()?.pane.read(cx).new_line()
    }

    /// The DM dock (tests).
    pub fn dock(&self) -> &Entity<super::direct::DirectDock> {
        &self.dock
    }

    /// The composer's files (tests).
    pub fn tray(&self) -> &Entity<UploadTray> {
        &self.tray
    }

    /// The composer (tests).
    pub fn composer(&self) -> &ComposerEditor {
        &self.composer
    }

    /// The composer's ring (tests).
    pub fn ring<'a>(&self, cx: &'a App) -> &'a Entity<super::composer_ring::ComposerRing> {
        self.message_box.read(cx).ring()
    }

    pub(crate) fn session(&self, cx: &gpui::App) -> Option<SessionId> {
        self.models.read(cx).navigator.read(cx).session()
    }

    /// Follows the navigator: opens the first text channel of a fresh
    /// session and swaps the message window when the channel changes. Where
    /// other content takes the chat's place, no window is open.
    pub(super) fn sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let m = self.models.read(cx);
        let (navigator, tree) = (m.navigator.clone(), m.shown_tree().clone());
        if let Some(gone) = navigator.update(cx, |n, _| n.take_gone()) {
            // The view moves on by itself; say why.
            let why = match gone {
                GonePlace::Channel => Key::ChatChannelGone,
                GonePlace::Dm => Key::DmClosedElsewhere,
                GonePlace::Group => Key::DmGroupLeft,
            };
            Toast::new(ToastKind::Info, Text::new(why)).show(cx);
        }
        let nav = navigator.read(cx);
        let (session, mut channel) = (nav.session(), nav.main_channel());
        let shows = (nav.main(), nav.moderation_open());
        let before = std::mem::replace(&mut self.shows, shows);
        // The first channel of a server opens by itself, over which the user
        // may have opened a list already.
        if before != shows && !matches!(before.0, Route::Server { .. }) {
            self.close_lists();
        }
        if let (Some(session), None) = (session, channel) {
            let first = tree
                .read(cx)
                .session()
                .filter(|s| *s == session)
                .and_then(|_| tree.read(cx).first_text_channel());
            if let Some(first) = first {
                navigator.update(cx, |n, cx| {
                    if n.open_channel(session, first) {
                        cx.notify();
                    }
                });
                channel = Some(first);
            }
        }
        if let Some(session) = session {
            self.member_rows.follow(session, window, cx);
        }
        if self
            .search_panel
            .as_ref()
            .is_some_and(|p| Some(p.session) != session)
        {
            self.search_panel = None;
        }
        // A thread opened over the results takes their place.
        if self.search_panel.is_some() && navigator.read(cx).thread_panel().is_some() {
            self.replace_search_panel(window, cx);
        }
        let target = (self.sync_age_gate(session.zip(channel), window, cx))
            .filter(|_| self.content(cx).is_none());
        if target != self.open.as_ref().map(|o| (o.session, o.channel)) {
            self.show_window(target, window, cx);
        } else if let Some(open) = &self.open {
            // The navigator may have left and come back since.
            let reading = open.pane.read(cx).reading();
            self.set_main_at_bottom(reading, cx);
        }
        self.update_placeholder(window, cx);
        self.open_pending_thread(cx);
        self.sync_pins(cx);
        self.sync_threads(cx);
        self.sync_media(window, cx);
        cx.notify();
    }

    /// The composer's text changed. An edit by the viewer is kept as the
    /// draft and tells the others the viewer types.
    fn composer_changed(&mut self, cx: &mut Context<Self>) {
        let text = self.composer.value(cx);
        if self.message_box.read(cx).restored(&text) {
            self.own_typing.put(&text);
        }
        if !self.own_typing.edited(&text) {
            return;
        }
        if let Some(open) = &self.open
            && !text.is_empty()
        {
            self.chat.typing(open.session, open.channel, cx);
        }
        self.message_box.update(cx, |b, cx| b.keep_draft(cx));
    }

    fn show_window(
        &mut self,
        target: Option<(SessionId, ChannelId)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.message_box.update(cx, |b, cx| b.park(window, cx));
        self.own_typing.put("");
        // An edit or a picker belongs to the channel it was started in.
        if let Some(old) = self.open.take() {
            old.pane.update(cx, Conversation::leave);
            self.drop_edit_in(old.channel, cx);
        }
        self.reaction_picker = None;
        let Some((session, channel)) = target else {
            self.tray.update(cx, |t, cx| t.show(None, window, cx));
            if self.content(cx).is_some() {
                // The message box is gone: the shell has the keys.
                focus_shell(&self.focus, &self.models, &self.overlay, window, cx);
            }
            return;
        };
        let entity = self
            .models
            .update(cx, |m, cx| m.window(WindowKey(channel), cx));
        self.today = today(self.models.read(cx).tz());
        self.today_cell.set(self.today);
        *self.names.borrow_mut() = Rc::new(NameIndex::build(self.models.read(cx), cx));
        let line = super::conversation::NewLine::default();
        let look: Rc<Cell<RowLook>> = Rc::default();
        let render_row = super::messages::row_renderer(super::messages::RowContext {
            today: Rc::clone(&self.today_cell),
            window: entity.clone(),
            models: self.models.clone(),
            shell: cx.entity().downgrade(),
            revealed: Revealed::default(),
            names: Rc::clone(&self.names),
            line: Rc::clone(&line),
            clock: super::rich::RelativeClock::default(),
            session,
            pressed_link: Rc::default(),
            look: Rc::clone(&look),
            quotes: Default::default(),
            plans: Default::default(),
        });
        let padding = Theme::of(cx).space.s4;
        let models = self.models.clone();
        let list = cx.new(|cx| {
            let mut l = MessageList::new(entity.clone(), render_row, cx);
            l.follow_density(look, true, cx);
            l.set_bottom_padding(padding, cx);
            l.set_start_view(Rc::new(super::messages::start_view(models, channel)), cx);
            l
        });
        let events = cx.subscribe(&list, move |this, _, ev: &MessageListEvent, cx| {
            this.on_list(channel, *ev, cx);
        });
        // A picture that finished loading, a download's progress or a
        // playing clip redraws the rows on screen.
        let redraw = list.downgrade();
        // The server refused a DM, or took one again.
        let mut media = vec![cx.observe_in(&entity, window, |this, _, window, cx| {
            let target = this.open.as_ref().map(|o| (o.session, o.channel));
            if this.posting.moved(&this.models, target, cx) {
                this.update_placeholder(window, cx);
                cx.notify();
            }
        })];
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
                channel,
                list: list.clone(),
                line,
                places: Rc::clone(&self.places),
                names: Rc::clone(&self.names),
                today: Rc::clone(&self.today_cell),
                cached: Some(cx.weak_entity()),
            };
            cx.new(|cx| Conversation::new(parts, cx))
        };
        let reading = cx.subscribe(&pane, |this, _, ev, cx| {
            let ConversationEvent::Reading(on) = ev;
            this.set_main_at_bottom(*on, cx);
        });
        self.set_main_at_bottom(pane.read(cx).reading(), cx);
        media.extend(owncord_services::uploads::follow_rows(&list, cx));
        self.open = Some(OpenWindow {
            session,
            channel,
            list,
            pane,
            _reading: reading,
            _events: events,
            _media: media,
        });
        let key = DraftKey { session, channel };
        self.tray.update(cx, |t, cx| t.show(Some(key), window, cx));
        let draft = (self.message_box).update(cx, |b, cx| b.enter(session, channel, window, cx));
        self.own_typing.put(&draft);
        focus_opened(&self.composer, &self.models, &self.overlay, window, cx);
        self.message_box
            .update(cx, |b, cx| b.refresh_autocomplete(window, cx));
    }

    /// Whether the settings window lies over the shell and has the keys:
    /// what happens here by itself leaves the focus there.
    pub(crate) fn under_settings(&self, cx: &App) -> bool {
        self.models.read(cx).navigator.read(cx).settings().is_some()
    }

    /// Turns the list's paging asks into client commands, and ends the
    /// flash of a jump.
    fn on_list(&mut self, channel: ChannelId, ev: MessageListEvent, cx: &mut Context<Self>) {
        if let MessageListEvent::Jumped { message, landing } = ev {
            self.jumped(channel, message, landing, cx);
            return;
        }
        let Some(session) = self.session(cx) else {
            return;
        };
        let w = WindowKey(channel);
        match ev {
            MessageListEvent::NeedOlder => self.chat.load_older(session, w, cx),
            MessageListEvent::NeedNewer => self.chat.load_newer(session, w, cx),
            MessageListEvent::AtLiveEdge => self.chat.release_history(session, w, cx),
            // The conversation's own view follows the rest.
            _ => {}
        }
    }

    /// A list answered a jump. A message it does not show is not marked, so
    /// it is not marked later when it loads; a notice says why.
    pub(crate) fn jumped(
        &mut self,
        channel: ChannelId,
        message: MessageId,
        landing: JumpLanding,
        cx: &mut Context<Self>,
    ) {
        let delay = match landing {
            JumpLanding::Found => JUMP_FLASH,
            JumpLanding::Gone | JumpLanding::Failed => Duration::ZERO,
        };
        super::search_panel::jump_notice(landing, cx);
        self.end_flash(channel, message, delay, cx);
    }

    /// Ends the flash on a jumped-to message after `delay` ([`JUMP_FLASH`],
    /// as the current client does). Only the newest jump's timer clears it,
    /// so a second jump to the same message flashes for the full time.
    fn end_flash(
        &mut self,
        channel: ChannelId,
        message: MessageId,
        delay: Duration,
        cx: &mut Context<Self>,
    ) {
        let seq = self.flash_seq.entry(channel).or_default();
        *seq = seq.wrapping_add(1);
        let seq = *seq;
        let models = self.models.clone();
        cx.spawn(async move |this, cx| {
            if !delay.is_zero() {
                cx.background_executor().timer(delay).await;
            }
            cx.update(|cx| {
                if this
                    .read_with(cx, |s, _| s.flash_seq.get(&channel) != Some(&seq))
                    .unwrap_or(true)
                {
                    return;
                }
                let Some(window) = models.read(cx).open_window(WindowKey(channel)).cloned() else {
                    return;
                };
                window.update(cx, |w, cx| {
                    if w.clear_highlight(message) {
                        cx.notify();
                    }
                });
            });
        })
        .detach();
    }

    fn set_main_at_bottom(&self, at: bool, cx: &mut Context<Self>) {
        let navigator = self.models.read(cx).navigator.clone();
        navigator.update(cx, |n, cx| {
            if n.set_main_at_bottom(at) {
                cx.notify();
            }
        });
    }

    /// The title of the open conversation when it is a DM, which the
    /// channel tree does not hold.
    pub fn open_dm_title(&self, cx: &App) -> Option<gpui::SharedString> {
        let open = self.open.as_ref()?;
        super::dm_data::dm_title(self.models.read(cx), open.session, open.channel, cx)
    }

    /// Gives the main composer the keyboard focus (the DM popup folded).
    pub(crate) fn focus_composer(&self, window: &mut Window, cx: &mut App) {
        self.composer.focus(window, cx);
    }

    fn update_placeholder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let target = self.open.as_ref().map(|o| (o.session, o.channel));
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
        let Some(channel) = self.open_channel() else {
            return;
        };
        let tree = self.models.read(cx).shown_tree().clone();
        let dm = self.open_dm_title(cx);
        let row = tree.read(cx).channel(channel);
        let voice = row.is_some_and(|c| c.kind == ChannelKind::Voice);
        let name = row.map(|c| c.name.to_string()).unwrap_or_default();
        let text = if super::offline::is_offline(&self.models, cx) {
            Text::new(Key::ComposerOffline)
        } else if let (Some(_), Some(open)) = (dm, &self.open) {
            super::dm_data::dm_placeholder(&self.models, open.session, channel, cx)
        } else if voice {
            Text::new(Key::ComposerPlaceholderVoice).arg("channel", name)
        } else {
            Text::new(Key::ComposerPlaceholder).arg("channel", name)
        };
        self.tray
            .update(cx, |t, cx| t.set_placeholder(text, window, cx));
    }

    /// Sends the main composer's text (Enter).
    pub fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.posting.locked() {
            return;
        }
        let tray = self.tray.clone();
        if (self.message_box).update(cx, |b, cx| b.send(&tray, window, cx)) {
            self.show_sent(&self.message_box, cx);
            self.own_typing.put("");
        }
    }

    /// Scrolls to the message the viewer just sent from `message_box`.
    pub(super) fn show_sent(&self, message_box: &Entity<MessageBox>, cx: &mut Context<Self>) {
        let pane = if *message_box == self.message_box {
            self.open.as_ref().map(|o| o.pane.clone())
        } else if message_box == self.thread_panel.read(cx).message_box() {
            self.thread_panel.read(cx).pane()
        } else {
            self.dock.read(cx).pane()
        };
        if let Some(pane) = pane {
            pane.update(cx, Conversation::show_sent);
        }
    }

    /// Whether the viewer waved at the "joined" row `message`.
    pub(crate) fn has_waved(&self, message: MessageId) -> bool {
        self.open
            .as_ref()
            .is_some_and(|o| self.waved.contains(&(o.session, message)))
    }

    /// Waves at the new member of the "joined" row `message`: an ordinary
    /// message that replies to it, once per row.
    pub(crate) fn wave(
        &mut self,
        channel: ChannelId,
        message: MessageId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = self.session(cx) else {
            return;
        };
        if self.has_waved(message) {
            return;
        }
        let to = ReplyTo {
            id: message,
            ping: true,
        };
        let sent = self
            .chat
            .send_reply(session, channel, "\u{1F44B}".to_owned(), to, cx);
        if let Ok(answer) = sent {
            self.waved.insert((session, message));
            window.refresh();
            cx.spawn(async move |this, cx| {
                if answer.await.is_err() {
                    this.update(cx, |this, cx| {
                        this.waved.remove(&(session, message));
                        cx.notify();
                    })
                    .ok();
                }
            })
            .detach();
        }
    }

    /// Adds the viewer's reaction `emoji` to `message` in `channel` (the
    /// message's own, which a DM popup's rows do not share with the main
    /// pane), or takes it off when `mine` (a click on a reaction chip,
    /// UI-27). Nothing happens while the viewer cannot react there.
    pub fn toggle_reaction(
        &mut self,
        channel: ChannelId,
        message: MessageId,
        emoji: String,
        mine: bool,
        cx: &mut Context<Self>,
    ) {
        if self.react_off(channel, cx).is_some() {
            return;
        }
        let action = if mine {
            ReactionAction::Remove
        } else {
            ReactionAction::Add
        };
        self.act(channel, message, MessageAction::React { emoji, action }, cx);
    }

    /// Opens `channel` (a click in the tree).
    pub fn select_channel(&mut self, channel: ChannelId, cx: &mut Context<Self>) {
        self.sidebar_overlay = false;
        let navigator = self.models.read(cx).navigator.clone();
        let Some(session) = navigator.read(cx).session() else {
            return;
        };
        navigator.update(cx, |n, cx| {
            if n.open_channel(session, channel) {
                cx.notify();
            }
        });
    }

    /// Joins the running call of the DM `dm` in `session` (Join on its row
    /// in the chat), unless the socket is down.
    pub fn join_dm_call(&mut self, session: SessionId, dm: ChannelId, cx: &mut Context<Self>) {
        let m = self.models.read(cx);
        if may_join(m, session, dm, cx) {
            self.chat.answer_call(session, dm, cx);
        }
        cx.notify();
    }

    /// Shows `message` (a reply's original, a pin, a message link). A
    /// conversation on screen scrolls where it is, a DM popup and a thread
    /// panel included; any other opens first, a thread beside its parent
    /// channel. A channel the viewer does not see is left alone.
    pub fn jump_to(&mut self, channel: ChannelId, message: MessageId, cx: &mut Context<Self>) {
        let m = self.models.read(cx);
        let navigator = m.navigator.clone();
        let nav = navigator.read(cx);
        let Some(session) = nav.session() else {
            return;
        };
        let shown = [nav.main_channel_shown(), nav.open_dm(), nav.thread_panel()];
        if !shown.contains(&Some(channel)) {
            let parent = m.threads.read(cx).get(session, channel).map(|t| t.parent);
            let main = parent.unwrap_or(channel);
            let seen = m.shown_tree().read(cx).channel(main).is_some()
                || m.direct.read(cx).is_dm(session, main);
            if !seen {
                return;
            }
            self.select_channel(main, cx);
            if parent.is_some() {
                navigator.update(cx, |n, cx| {
                    if n.open_thread(channel) {
                        cx.notify();
                    }
                });
            }
        }
        self.chat
            .jump_to_message(session, WindowKey(channel), message, cx);
    }

    /// A click on voice channel `channel`'s row: joins it, unless the
    /// user is joining it already or the socket is down; the channel of the
    /// call held now opens the call view (the current client's
    /// `voiceChannelClick`).
    pub fn click_voice_channel(&mut self, channel: ChannelId, cx: &mut Context<Self>) {
        self.sidebar_overlay = false;
        let m = self.models.read(cx);
        let Some(session) = m.navigator.read(cx).session() else {
            return;
        };
        let voice = m.voice.read(cx);
        if self.call.is_some() && voice.held() && voice.place() == Some((session, channel)) {
            self.models.update(cx, |m, cx| m.open_call(cx));
        } else if may_join(m, session, channel, cx) {
            self.chat.join_voice(session, channel, cx);
        }
        cx.notify();
    }

    /// The user bar's voice buttons now.
    pub fn voice_buttons(&self, cx: &App) -> super::chrome::VoiceButtons {
        let v = self.models.read(cx).voice.read(cx);
        super::chrome::voice_buttons(v)
    }

    /// Replaces the clock the mute and deafen press budget reads.
    pub fn set_clock(&mut self, clock: impl Fn() -> std::time::Instant + 'static) {
        self.clock = Rc::new(clock);
    }

    /// The user bar's mic button.
    pub fn toggle_mute(&mut self, cx: &mut Context<Self>) {
        let now = (self.clock)();
        let controls = self.models.update(cx, |m, cx| m.toggle_mute(now, cx));
        for c in controls {
            self.chat.set_voice_control(c, cx);
        }
    }

    /// The user bar's deafen button.
    pub fn toggle_deafen(&mut self, cx: &mut Context<Self>) {
        let now = (self.clock)();
        let controls = self.models.update(cx, |m, cx| m.toggle_deafen(now, cx));
        for c in controls {
            self.chat.set_voice_control(c, cx);
        }
    }

    pub(crate) fn toggle_members(
        &mut self,
        _: &ToggleMembers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_popout(cx);
        // With the results open the toggle shows the member list instead,
        // also one that was hidden before the search.
        if self.search_panel.is_some() {
            self.replace_search_panel(window, cx);
            if Self::fold(window) != Fold::Wide {
                self.members_overlay = true;
                self.sidebar_overlay = false;
            } else {
                let navigator = self.models.read(cx).navigator.clone();
                navigator.update(cx, |n, cx| {
                    if n.show_members(true) {
                        cx.notify();
                    }
                });
            }
            cx.notify();
            return;
        }
        if Self::fold(window) != Fold::Wide {
            self.members_overlay = !self.members_overlay;
            self.sidebar_overlay = false;
            if self.members_overlay && Self::fold(window) == Fold::Narrow {
                self.close_thread(cx);
            }
            cx.notify();
            return;
        }
        let navigator = self.models.read(cx).navigator.clone();
        navigator.update(cx, |n, cx| {
            n.toggle_members();
            cx.notify();
        });
        cx.notify();
    }

    /// The menu button of the narrow layout.
    pub(crate) fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        self.sidebar_overlay = !self.sidebar_overlay;
        self.members_overlay = false;
        cx.notify();
    }

    /// Closes the channel and the member list where they are over the chat.
    /// Returns whether one was open.
    fn close_lists(&mut self) -> bool {
        let sidebar = std::mem::take(&mut self.sidebar_overlay);
        std::mem::take(&mut self.members_overlay) || sidebar
    }

    /// Escape closes an open overlay panel; other keys pass.
    pub(super) fn close_overlays(
        &mut self,
        ev: &gpui::KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if ev.keystroke.key != "escape" || ev.keystroke.modifiers.modified() {
            return;
        }
        if std::mem::take(&mut self.escape_ends_composition) {
            // The input method's own Escape: it ended the composition only.
            cx.stop_propagation();
            return;
        }
        let search_overlay = self.search_panel.is_some() && Self::fold(window) != Fold::Wide;
        let sidebar = self.sidebar_overlay || Self::fold(window) != Fold::Narrow;
        if self.close_skin_tones(window, cx)
            || self.close_reaction_picker(window, cx)
            || self.close_volume_menu(window, cx)
            || self.cancel_room_status(window, cx)
            || (self.voice_panel.update(cx, |p, cx| p.close_card(cx)) && sidebar)
            || self.close_popout(cx)
        {
            cx.stop_propagation();
        } else if self.members_overlay || self.sidebar_overlay || self.status_menu || search_overlay
        {
            if search_overlay {
                self.close_search_panel(window, cx);
            }
            self.members_overlay = false;
            self.sidebar_overlay = false;
            self.status_menu = false;
            cx.stop_propagation();
            cx.notify();
        } else if self.escape_writing(window, cx) || self.escape_recording(window, cx) {
            cx.stop_propagation();
        } else if self.dock.update(cx, |d, cx| d.escape(window, cx)) {
            // The "+N" menu, the Direct panel, or the DM popup closed.
            cx.stop_propagation();
        } else if self.editing.is_some() {
            self.cancel_edit(window, cx);
            cx.stop_propagation();
        } else if self.message_box.read(cx).replying().is_some() {
            self.message_box.update(cx, |b, cx| b.cancel_reply(cx));
            cx.stop_propagation();
        } else if self.close_thread_pins(cx) || self.close_thread(cx) {
            cx.stop_propagation();
        } else if let Some(open) = &self.open
            && open.pane.clone().update(cx, Conversation::escape)
        {
            // Nothing left to close: back to the newest message.
            cx.stop_propagation();
        } else if self.decline_age(cx) {
            cx.stop_propagation();
        }
    }

    /// Whether the member list has a column of its own at `fold`.
    pub(super) fn members_docked(fold: Fold, open: bool) -> bool {
        fold == Fold::Wide && open
    }

    /// The fold for `window`'s width now.
    pub fn fold(window: &Window) -> Fold {
        Fold::for_width(f32::from(window.viewport_size().width))
    }
}

impl Render for ServerShell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.settle_pick(window, cx);
        let t = *Theme::of(cx);
        let fold = Self::fold(window);
        if fold == Fold::Wide && self.members_overlay {
            // Widened with the list open: it docks instead of vanishing.
            self.members_overlay = false;
            let navigator = self.models.read(cx).navigator.clone();
            cx.defer(move |cx| {
                navigator.update(cx, |n, cx| {
                    if n.show_members(true) {
                        cx.notify();
                    }
                });
            });
        }
        if fold != Fold::Narrow {
            self.sidebar_overlay = false;
        }
        let scale = window.scale_factor();
        let members = self.models.read(cx).navigator.read(cx).members_open();
        let searching = self.search_panel.is_some();
        // The search results take the place of the thread and the members.
        // The open post of a forum's reader gets the room.
        let reading = fold != Fold::Narrow
            && self.thread_panel.read(cx).thread().is_some()
            && !searching
            && self.models.read(cx).reads_beside(cx);
        let thread = (!searching && self.thread_panel.read(cx).thread().is_some()).then(|| {
            div()
                .relative()
                .h_full()
                .map(|d| {
                    if reading {
                        d.flex_1().min_w_0()
                    } else {
                        d.flex_none()
                    }
                })
                .child(self.thread_panel.clone())
                .children(super::pins::thread_pins(self, scale, cx))
        });
        let popout = super::pins::pins_popout(self, window, cx)
            .or_else(|| super::thread_list::threads_popout(self, window, cx));
        let search_in_layout = fold == Fold::Wide && searching;
        let members_in_layout = Self::members_docked(fold, members) && !searching;
        let (thread_docked, thread_over) = match thread {
            Some(p) if fold != Fold::Narrow => (Some(p), None),
            p => (None, p),
        };
        let overlay = |d: gpui::Div| {
            d.absolute()
                .occlude()
                .top_0()
                .bottom_0()
                .flex()
                .shadow_lg()
                .rounded(t.radius.lg)
        };
        let call = super::ended_call::bar(self, cx);
        if let Some(page) = super::ended::page(self, call.is_some(), cx) {
            return div()
                .id("server-shell")
                .track_focus(&self.focus)
                .relative()
                .size_full()
                .flex()
                .flex_col()
                .bg(t.colors.bg_tertiary)
                .text_color(t.colors.text_normal)
                .child(super::chrome::top_bar(self, window, cx))
                .child(page)
                .children(call)
                .child(self.overlay.clone());
        }
        div()
            .id("server-shell")
            .key_context(SHELL_CONTEXT)
            .track_focus(&self.focus)
            .map(|el| super::shortcuts::on_actions(el, cx))
            .on_action(cx.listener(Self::toggle_members))
            .on_key_down(cx.listener(Self::on_key))
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(t.colors.bg_tertiary)
            .text_color(t.colors.text_normal)
            .child(super::chrome::top_bar(self, window, cx))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .gap(t.space.s2)
                    .px(t.space.s2)
                    // A press beside an open list closes it, and does what it
                    // does there too. The lists and their menus are over this.
                    .when(self.members_overlay || self.sidebar_overlay, |d| {
                        d.capture_any_mouse_down(cx.listener(|this, _, _, cx| {
                            if this.close_lists() {
                                cx.notify();
                            }
                        }))
                    })
                    .when(fold != Fold::Narrow, |d| {
                        d.child(CachedColumn::column(
                            &self.sidebar_pane,
                            t.layout.sidebar_width,
                        ))
                    })
                    .child(
                        super::messages::main_pane(self, window, cx).when(reading, |d| {
                            let beside = if members_in_layout {
                                t.layout.member_list_width
                            } else {
                                px(0.)
                            };
                            let room =
                                window.viewport_size().width - t.layout.sidebar_width - beside;
                            d.flex_none().w((room * 0.36).clamp(px(300.), px(440.)))
                        }),
                    )
                    .children(thread_docked)
                    .when(members_in_layout, |d| {
                        d.child(self.right_column(window, cx))
                    })
                    .when_some(thread_over, |d, p| {
                        d.child(
                            overlay(div())
                                .debug_selector(|| "thread-overlay".into())
                                .right(t.space.s2)
                                .child(p),
                        )
                    })
                    .when(search_in_layout, |d| {
                        d.child(super::search_panel::search_panel(self, window, cx))
                    })
                    .when(searching && !search_in_layout, |d| {
                        d.child(
                            overlay(div())
                                .debug_selector(|| "search-overlay".into())
                                .right(t.space.s2)
                                .child(super::search_panel::search_panel(self, window, cx)),
                        )
                    })
                    .when(self.members_overlay, |d| {
                        d.child(
                            overlay(div())
                                .debug_selector(|| "member-overlay".into())
                                .right(t.space.s2)
                                .child(self.right_column(window, cx)),
                        )
                    })
                    .when(self.sidebar_overlay, |d| {
                        d.child(
                            overlay(div())
                                .debug_selector(|| "sidebar-overlay".into())
                                .left(t.space.s2)
                                .child(CachedColumn::column(
                                    &self.sidebar_pane,
                                    t.layout.sidebar_width,
                                )),
                        )
                    })
                    .children(popout),
            )
            .child(super::chrome::bottom_bar(self, fold, window, cx))
            .children(self.mini_player())
            .children(self.picker_view())
            .children(self.volume_menu.clone())
            .children(self.share_picker())
            .child(self.overlay.clone())
    }
}

#[cfg(test)]
mod tests {
    use gpui::{TestAppContext, px, size};
    use owncord_viewmodel::fixtures;

    use super::*;

    struct NoChat;

    impl ChatActions for NoChat {
        fn send_message(
            &self,
            _: SessionId,
            _: ChannelId,
            _: String,
            _: &mut gpui::App,
        ) -> Result<crate::SendAnswer, crate::SendRejected> {
            Ok(gpui::Task::ready(Ok(())))
        }
        fn send_reply(
            &self,
            _: SessionId,
            _: ChannelId,
            _: String,
            _: owncord_client::types::ReplyTo,
            _: &mut gpui::App,
        ) -> Result<crate::SendAnswer, crate::SendRejected> {
            Ok(gpui::Task::ready(Ok(())))
        }
        fn poll_action(
            &self,
            _: SessionId,
            _: owncord_client::types::PollAction,
            _: &mut gpui::App,
        ) -> gpui::Task<Option<owncord_client::types::ActionOutcome>> {
            gpui::Task::ready(None)
        }
        fn forward(
            &self,
            _: SessionId,
            _: owncord_client::types::ForwardAction,
            _: &mut gpui::App,
        ) -> gpui::Task<Option<owncord_client::types::ActionOutcome>> {
            gpui::Task::ready(None)
        }
        fn new_message_id(
            &self,
            _: SessionId,
            _: &mut gpui::App,
        ) -> gpui::Task<Option<owncord_client::types::ClientMessageId>> {
            gpui::Task::ready(None)
        }
        fn thread_action(
            &self,
            _: SessionId,
            _: owncord_client::types::ThreadAction,
            _: &mut gpui::App,
        ) -> gpui::Task<Option<owncord_client::types::ActionOutcome>> {
            gpui::Task::ready(None)
        }
        fn set_sidebar_pin(
            &self,
            _: SessionId,
            _: ChannelId,
            _: bool,
            _: &mut gpui::App,
        ) -> gpui::Task<Option<owncord_client::types::ActionOutcome>> {
            gpui::Task::ready(None)
        }
        fn load_reaction_users(
            &self,
            _: SessionId,
            _: ChannelId,
            _: owncord_client::types::MessageId,
            _: &str,
            _: &mut gpui::App,
        ) -> gpui::Task<Option<Vec<owncord_client::types::ReactionUser>>> {
            gpui::Task::ready(None)
        }
        fn load_thread(
            &self,
            _: SessionId,
            _: ChannelId,
            _: &mut App,
        ) -> gpui::Task<owncord_client::types::JumpLanding> {
            gpui::Task::ready(owncord_client::types::JumpLanding::Failed)
        }
        fn load_message(
            &self,
            _: SessionId,
            _: ChannelId,
            _: MessageId,
            _: &mut App,
        ) -> gpui::Task<Option<std::sync::Arc<owncord_client::types::MessageRow>>> {
            gpui::Task::ready(None)
        }
        fn load_threads(
            &self,
            _: SessionId,
            _: ChannelId,
            _: owncord_client::types::ThreadQuery,
            _: &mut gpui::App,
        ) -> gpui::Task<Option<owncord_client::types::ThreadPage>> {
            gpui::Task::ready(None)
        }
        fn load_pins(
            &self,
            _: SessionId,
            _: ChannelId,
            _: &mut gpui::App,
        ) -> gpui::Task<Option<Vec<std::sync::Arc<owncord_client::types::MessageRow>>>> {
            gpui::Task::ready(None)
        }
        fn retry_message(
            &self,
            _: SessionId,
            _: owncord_client::types::ClientMessageId,
            _: &mut gpui::App,
        ) {
        }
        fn discard_message(
            &self,
            _: SessionId,
            _: owncord_client::types::ClientMessageId,
            _: &mut gpui::App,
        ) {
        }
        fn keep_draft(
            &self,
            _: SessionId,
            _: ChannelId,
            _: owncord_client::types::SavedDraft,
            _: &mut gpui::App,
        ) {
        }
        fn typing(&self, _: SessionId, _: ChannelId, _: &mut gpui::App) {}
        fn read_requests(&self, _: SessionId, _: &mut gpui::App) {}
        fn mark_read(&self, _: SessionId, _: Vec<ChannelId>, _: &mut gpui::App) {}
        fn message_action(
            &self,
            _: SessionId,
            _: ChannelId,
            _: owncord_client::types::MessageId,
            _: owncord_client::types::MessageAction,
            _: &mut gpui::App,
        ) -> gpui::Task<Option<owncord_client::types::ActionOutcome>> {
            gpui::Task::ready(None)
        }
        fn load_older(&self, _: SessionId, _: WindowKey, _: &mut gpui::App) {}
        fn load_newer(&self, _: SessionId, _: WindowKey, _: &mut gpui::App) {}
        fn release_history(&self, _: SessionId, _: WindowKey, _: &mut gpui::App) {}
        fn jump_to_present(&self, _: SessionId, _: WindowKey, _: &mut gpui::App) {}
        fn mark_seen(&self, _: SessionId, _: ChannelId, _: MessageId, _: &mut gpui::App) {}
        fn set_presence(
            &self,
            _: SessionId,
            _: owncord_client::types::PresenceChange,
            _: &mut gpui::App,
        ) {
        }
        fn retry_now(&self, _: SessionId, _: &mut gpui::App) {}
        fn join_voice(&self, _: SessionId, _: ChannelId, _: &mut gpui::App) {}
        fn leave_voice(&self, _: SessionId, _: &mut gpui::App) {}
        fn set_voice_control(&self, _: owncord_viewmodel::VoiceControl, _: &mut gpui::App) {}
        fn log_out(&self, _: SessionId, _: &mut gpui::App) {}
        fn close_server(&self, _: SessionId, _: &mut gpui::App) {}
        fn saved_servers(&self) -> Vec<owncord_client::SavedServer> {
            Vec::new()
        }
        fn mark_server_read(&self, _: SessionId, _: &mut gpui::App) {}
        fn remove_server(&self, _: SessionId, _: &mut gpui::App) {}
        fn trust_certificate(
            &self,
            _: SessionId,
            _: owncord_client::types::PendingCert,
            _: &mut gpui::App,
        ) {
        }
        fn open_dm(&self, _: SessionId, _: owncord_client::types::UserId, _: &mut gpui::App) {}
        fn dm_action(&self, _: SessionId, _: crate::DmAction, _: crate::DmDone, _: &mut gpui::App) {
        }
        fn create_group_dm(
            &self,
            _: SessionId,
            _: Vec<owncord_client::types::UserId>,
            _: String,
            _: crate::GroupCreated,
            _: &mut gpui::App,
        ) {
        }
        fn accept_request(
            &self,
            _: SessionId,
            _: owncord_client::types::DmRequestId,
            _: crate::RequestAccepted,
            _: &mut gpui::App,
        ) {
        }
        fn dismiss_request(
            &self,
            _: SessionId,
            _: owncord_client::types::DmRequestId,
            _: crate::Dismissal,
            _: crate::DmDone,
            _: &mut gpui::App,
        ) {
        }
        fn search(
            &self,
            _: SessionId,
            _: owncord_client::types::SearchRequest,
            _: &mut gpui::App,
        ) -> gpui::Task<
            Result<owncord_client::types::SearchPage, owncord_client::types::SearchFailure>,
        > {
            gpui::Task::ready(Err(owncord_client::types::SearchFailure::Other))
        }
        fn jump_to_message(&self, _: SessionId, _: WindowKey, _: MessageId, _: &mut gpui::App) {}
    }

    /// A day that passed while the machine slept (the midnight timer did
    /// not run) is caught when the window becomes active again.
    #[gpui::test]
    fn the_day_moves_on_when_the_window_becomes_active(cx: &mut TestAppContext) {
        owncord_ui::testing::init(cx);
        let models = cx.update(|cx| {
            let m = cx.new(|cx| ViewModels::new(cx, TimeZone::UTC, Rc::new(|_| {})));
            fixtures::load(&m, SessionId::new(3).unwrap(), 4, cx);
            m
        });
        let m = models.clone();
        let (shell, _, mut vcx) =
            owncord_ui::testing::open_window(cx, size(px(1280.), px(720.)), move |w, cx| {
                cx.new(|cx| ServerShell::new(m, Rc::new(NoChat), w, cx))
            });
        vcx.run_until_parked();
        let now = vcx.read_entity(&shell, |s, _| s.today);
        let stale = now.yesterday().unwrap();
        vcx.update(|_, cx| shell.update(cx, |s, _| s.today = stale));

        vcx.deactivate_window();
        assert_eq!(
            vcx.read_entity(&shell, |s, _| s.today),
            stale,
            "no refresh on blur"
        );
        vcx.update(|window, _| window.activate_window());
        vcx.run_until_parked();
        assert_eq!(vcx.read_entity(&shell, |s, _| s.today), now);
    }
}
