//! What of the shell its cached parts show (D-565). The shell changes with
//! every key in its search field and every pointer that crosses its bars, and
//! a part is drawn again only when what it takes from the shell is another.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use gpui::{AnyView, App, Entity};
use owncord_client::types::{ChannelId, MessageId, PostingLock, SessionId, UserId};
use owncord_viewmodel::{Date, now_unix_ms};

use super::super::direct::DirectDock;
use super::super::member_rows::MemberRows;
use super::super::message_actions::Editing;
use super::super::message_box::MessageBox;
use super::super::message_pick::Picked;
use super::super::poll_card::PollCards;
use super::super::thread_panel::ThreadPanel;
use super::super::voice_rooms::Rooms;
use super::super::{channel_moves::InAir, content::ContentSlots};
use super::{OpenWindow, ServerShell};
use crate::ChatActions;

/// The fields a part shows something of.
struct Shown<'a> {
    chat: &'a Rc<dyn ChatActions>,
    open: Option<&'a OpenWindow>,
    today: Date,
    waved: &'a HashSet<(SessionId, MessageId)>,
    all_threads: &'a HashSet<(SessionId, ChannelId)>,
    boxes: (
        &'a Entity<MessageBox>,
        &'a Entity<ThreadPanel>,
        &'a Entity<DirectDock>,
    ),
    editing: Option<&'a Editing>,
    polls: &'a PollCards,
    picked: Option<&'a Picked>,
    member_rows: &'a MemberRows,
    rooms: &'a Rooms,
    in_air: Option<&'a InAir>,
    contents: &'a ContentSlots,
}

impl ServerShell {
    fn shown_fields(&self) -> Shown<'_> {
        // Named one by one, so a new field does not compile until it stands
        // among those a part shows, or among those none does.
        #[rustfmt::skip]
        let Self {
            chat, open, today, waved, all_threads, message_box, thread_panel, dock,
            editing, polls, picked, member_rows, rooms, in_air, contents,
            // Asked beside them.
            call: _, models: _,
            // Shared with the rows; whoever changes the names measures the
            // rows again.
            names: _, today_cell: _,
            // Views of their own in the parts.
            voice_panel: _, room_info: _,
            // The rows give and take it; the focus draws the window itself.
            channel_rows: _, focus: _,
            // Shown by the results of a search alone (`search_shows`).
            search_panel: _, age_gate: _,
            // The bars, the panes beside the parts, and what lies over them.
            composer: _, tray: _, posting: _, tabs_width: _, tab_over: _,
            search: _, search_pick: _, jump_list: _, jump_scroll: _, search_mode: _,
            search_suggest: _, search_short: _, members_overlay: _, sidebar_overlay: _,
            status_menu: _, own_status: _, overlay: _, group: _, pins: _, thread_pins_of: _,
            thread_pins: _, threads: _, media: _, popout_focus: _, popout_buttons: _,
            popout_rows: _, reaction_picker: _, picker_shut_at: _, confirm: _,
            confirm_about: _, consent: _, viewer: _, full_video: _, typing: _, offline: _,
            call_panel: _, waiting_notice: _, voice_strip: _, ping: _, voice_buttons: _,
            voice_password: _, volume_menu: _, server_tabs: _, halted: _, own_face: _,
            identity_ask: _,
            // Not drawn.
            shows: _, own_typing: _, pinning: _, sent_edit: _, edits_sent: _,
            escape_ends_composition: _,
            pins_ticket: _, reactors: _, flash_seq: _, pending_thread: _, pending_hit: _,
            clock: _, unread_rev: _, sidebar_pane: _, member_pane: _, search_pane: _, _subscriptions: _,
            _new_day: _,
        } = self;
        Shown {
            chat,
            open: open.as_ref(),
            today: *today,
            waved,
            all_threads,
            boxes: (message_box, thread_panel, dock),
            editing: editing.as_ref(),
            polls,
            picked: picked.as_ref(),
            member_rows,
            rooms,
            in_air: in_air.as_ref(),
            contents,
        }
    }

    /// What the sidebar shows of the shell.
    pub(in super::super) fn sidebar_shows(&self, cx: &App) -> impl PartialEq + use<> {
        let s = self.shown_fields();
        let timers = (s.rooms.timers.iter()).map(|(c, t)| (*c, t.entity_id()));
        // The field draws itself, not the line under it.
        let editing = (s.rooms.editing.as_ref()).map(|e| (e.session, e.channel, e.too_long(cx)));
        (
            s.in_air.map(InAir::shown),
            // A timer draws itself.
            (timers.collect::<HashMap<_, _>>(), editing, s.rooms.call),
            s.all_threads.clone(),
            self.preview_id(),
            self.muted_for_you(cx),
            // A voice channel that cannot be joined says why.
            self.joining_lock(cx),
        )
    }

    /// Who in the rooms the viewer turned off for themselves. Kept by the
    /// client, which tells nobody.
    fn muted_for_you(&self, cx: &App) -> Vec<UserId> {
        let Some(session) = self.session(cx) else {
            return Vec::new();
        };
        let tree = self.models.read(cx).shown_tree().read(cx);
        let rooms = tree.groups().iter().flat_map(|g| &g.channels);
        let people = rooms.flat_map(|c| tree.voice_participants(c.id));
        let off = |user| (self.chat.peer_sound(session, user, cx).heard()).percent() == 0;
        people.map(|p| p.user).filter(|u| off(*u)).collect()
    }

    /// What the member list shows of the shell.
    pub(in super::super) fn members_show(&self, cx: &App) -> impl PartialEq + use<> {
        let s = self.shown_fields();
        let under = s.contents.under_members();
        (
            s.open.map(|o| (o.session, o.channel)),
            (s.member_rows.search_open()).then(|| s.member_rows.search().value(cx)),
            under.as_ref().map(AnyView::entity_id),
            // "Join" is off as long as it lasts.
            self.timed_out(cx),
        )
    }

    /// What keeps the viewer from every voice channel, as long as it lasts.
    fn joining_lock(&self, cx: &App) -> Option<PostingLock> {
        let (session, now) = (self.session(cx)?, now_unix_ms());
        self.models.read(cx).joining_lock(session, now, cx)
    }

    /// Until when the viewer is timed out, while they are.
    fn timed_out(&self, cx: &App) -> Option<i64> {
        let (session, now) = (self.session(cx)?, now_unix_ms());
        self.models.read(cx).timed_out_until(session, now, cx)
    }

    /// What messages show of the shell, in whichever pane they are.
    pub(in super::super) fn messages_show(&self, cx: &App) -> impl PartialEq + use<> {
        let s = self.shown_fields();
        let (main, thread, dock) = s.boxes;
        let boxes = [
            main,
            thread.read(cx).message_box(),
            dock.read(cx).message_box(),
        ];
        (
            (
                self.session(cx),
                s.open.map(|o| (o.session, o.channel)),
                s.today,
            ),
            boxes.map(|b| b.read(cx).replying().map(|r| r.message)),
            s.editing
                .map(|e| (e.row.key, e.list.entity_id(), e.error.clone())),
            s.picked.map(Picked::shown),
            (s.waved.clone(), s.polls.1),
            (self.timed_out(cx), s.chat.developer_mode()),
        )
    }

    /// What the results of a search show of the shell.
    pub(in super::super) fn search_shows(&self, cx: &App) -> impl PartialEq + use<> {
        let panel = self.search_panel.as_ref().map(|p| {
            let r = &p.results;
            let results = (r.generation(), r.status(), r.hits().len(), r.has_more());
            (p.session, results, p.scope, p.sort, p.pick, p.steps)
        });
        let open = self.open.as_ref().map(|o| (o.session, o.channel));
        (panel, open, self.today, self.asks_age(), self.session(cx))
    }

    /// Times the results of a search were drawn (tests).
    pub fn search_draws(&self, cx: &App) -> u64 {
        self.search_pane.read(cx).draws()
    }
}
