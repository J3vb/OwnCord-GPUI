//! `ViewModels`: routes delta groups from the event pump to the entities
//! and notifies only the entities that changed (section 4.7: chatty data
//! never wakes the message list).

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui::{App, AppContext as _, Entity, Task, WeakEntity};
use jiff::tz::TimeZone;
use owncord_bridge::{EventPump, PumpBudget, Wake};
use owncord_client::types::{DeltaGroup, DeltaKind, SessionId, SharedAccumulator, WindowKey};

use crate::activity::Activity;
use crate::channel_tree::ChannelTree;
use crate::composer_draft::ComposerDrafts;
use crate::member_list::MemberList;
use crate::message_window::MessageWindow;
use crate::navigator::Navigator;
use crate::server_list::ServerList;
use crate::source::AccumulatorSource;

/// Most ended sessions remembered (their late groups are dropped). Session
/// ids only grow, so older ones are covered by [`ViewModels::floor`].
const ENDED_KEPT: usize = 64;

/// What one group did (tests and counters).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Applied {
    /// The group belonged to an ended session and was dropped.
    pub dropped: bool,
    /// The channel tree changed.
    pub tree: bool,
    /// The member list changed.
    pub members: bool,
    /// Unread counters or typing changed.
    pub activity: bool,
    /// Message windows that changed.
    pub windows: usize,
    /// The group ended its session.
    pub ended: bool,
}

/// Called once per applied `SessionEnded` barrier (the app passes
/// `ClientHandle::ack_session_ended`).
pub type OnSessionEnded = Rc<dyn Fn(SessionId)>;

/// The app's view-model entities and the delta routing between them.
pub struct ViewModels {
    /// The server list (top bar).
    pub servers: Entity<ServerList>,
    /// The channel tree of the live session.
    pub tree: Entity<ChannelTree>,
    /// The member list of the live session.
    pub members: Entity<MemberList>,
    /// Unread counters and typing, by session.
    pub activity: Entity<Activity>,
    /// Navigation.
    pub navigator: Entity<Navigator>,
    /// Unsent composer text per conversation (no observers).
    pub drafts: Entity<ComposerDrafts>,
    windows: HashMap<WindowKey, Entity<MessageWindow>>,
    tz: TimeZone,
    ended: Vec<SessionId>,
    floor: u64,
    on_ended: OnSessionEnded,
}

impl std::fmt::Debug for ViewModels {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ViewModels")
            .field("windows", &self.windows.len())
            .field("ended", &self.ended)
            .finish_non_exhaustive()
    }
}

impl ViewModels {
    /// Creates the entities. Times are shown in `tz` (read once at start,
    /// off the frame path).
    pub fn new(cx: &mut App, tz: TimeZone, on_ended: OnSessionEnded) -> Self {
        Self {
            servers: cx.new(|_| ServerList::new()),
            tree: cx.new(|_| ChannelTree::new()),
            members: cx.new(|_| MemberList::new()),
            activity: cx.new(|_| Activity::new()),
            navigator: cx.new(|_| Navigator::new()),
            drafts: cx.new(|_| ComposerDrafts::new()),
            windows: HashMap::new(),
            tz,
            ended: Vec::new(),
            floor: 0,
            on_ended,
        }
    }

    /// The time zone message times are shown in.
    pub fn tz(&self) -> &TimeZone {
        &self.tz
    }

    /// The window entity for `key` if one exists; never creates one.
    pub fn open_window(&self, key: WindowKey) -> Option<&Entity<MessageWindow>> {
        self.windows.get(&key)
    }

    /// The window entity for `key`, created empty on first use.
    pub fn window(&mut self, key: WindowKey, cx: &mut App) -> Entity<MessageWindow> {
        let tz = self.tz.clone();
        self.windows
            .entry(key)
            .or_insert_with(|| cx.new(|_| MessageWindow::new(key, tz)))
            .clone()
    }

    fn is_ended(&self, s: SessionId) -> bool {
        s.get() <= self.floor || self.ended.contains(&s)
    }

    fn remember_ended(&mut self, s: SessionId) {
        self.ended.push(s);
        if self.ended.len() > ENDED_KEPT {
            // Keep the newest; everything up to the oldest dropped id is
            // covered by the floor (session ids only grow).
            self.ended.sort_unstable();
            let cut = self.ended.len() - ENDED_KEPT;
            if let Some(last) = self.ended.drain(..cut).next_back() {
                self.floor = self.floor.max(last.get());
            }
        }
    }

    /// Applies one group: whole, in order, then one notify per changed
    /// entity.
    pub fn apply_group(&mut self, group: DeltaGroup, cx: &mut App) -> Applied {
        let session = group.session_id;
        if self.is_ended(session) {
            return Applied {
                dropped: true,
                ..Applied::default()
            };
        }
        let mut out = Applied::default();
        let mut touched: Vec<WindowKey> = Vec::new();
        for delta in &group.deltas {
            match &delta.kind {
                DeltaKind::ChannelTreeChanged { .. } | DeltaKind::ChannelRemoved { .. } => {
                    out.tree |= self.tree.update(cx, |t, _| t.apply(delta));
                    if let DeltaKind::ChannelRemoved { channel } = &delta.kind {
                        if let Some(w) = self.windows.remove(&WindowKey(*channel)) {
                            drop(w);
                        }
                        self.drafts
                            .update(cx, |d, _| d.channel_removed(session, *channel));
                        out.activity |= self.activity.update(cx, |a, _| a.apply(delta));
                        // Leave the channel before observers of the tree
                        // look for it (the shell then opens the first one).
                        self.navigator.update(cx, |n, cx| {
                            if n.channel_removed(session, *channel) {
                                cx.notify();
                            }
                        });
                    }
                }
                DeltaKind::SessionEnded => {
                    out.ended = true;
                    out.tree |= self.tree.update(cx, |t, _| t.apply(delta));
                    out.members |= self.members.update(cx, |m, _| m.apply(delta));
                    out.activity |= self.activity.update(cx, |a, _| a.apply(delta));
                    for (key, w) in &self.windows {
                        if w.update(cx, |w, _| w.apply(delta)) && !touched.contains(key) {
                            touched.push(*key);
                        }
                    }
                }
                DeltaKind::MembersSnapshot { .. }
                | DeltaKind::MemberChanged { .. }
                | DeltaKind::MemberRemoved { .. }
                | DeltaKind::PresenceChanged { .. }
                | DeltaKind::RolesChanged { .. }
                | DeltaKind::TimeoutsChanged { .. } => {
                    out.members |= self.members.update(cx, |m, _| m.apply(delta));
                }
                DeltaKind::UnreadChanged { .. } | DeltaKind::TypingChanged { .. } => {
                    out.activity |= self.activity.update(cx, |a, _| a.apply(delta));
                }
                kind => {
                    if let Some(key) = kind.window() {
                        let w = self.window(key, cx);
                        if w.update(cx, |w, _| w.apply(delta)) && !touched.contains(&key) {
                            touched.push(key);
                        }
                    }
                }
            }
        }
        if out.tree {
            self.tree.update(cx, |_, cx| cx.notify());
        }
        if out.members {
            self.members.update(cx, |_, cx| cx.notify());
        }
        if out.activity {
            let (unread, mentions) = self.activity.read(cx).totals(session);
            self.activity.update(cx, |_, cx| cx.notify());
            self.servers.update(cx, |s, cx| {
                if s.set_unread(session, unread, mentions) {
                    cx.notify();
                }
            });
        }
        for key in &touched {
            if let Some(w) = self.windows.get(key) {
                w.update(cx, |_, cx| cx.notify());
            }
        }
        out.windows = touched.len();
        if out.ended {
            self.remember_ended(session);
            self.windows.clear();
            self.drafts.update(cx, |d, _| d.session_ended(session));
            self.servers.update(cx, |s, cx| {
                if s.session_ended(session) {
                    cx.notify();
                }
            });
            self.navigator.update(cx, |n, cx| {
                if n.session() == Some(session) && n.show_connect() {
                    cx.notify();
                }
            });
            (self.on_ended)(session);
        }
        out
    }
}

/// Starts the event pump: waits for wakes from the client's accumulator and
/// applies whole groups to `models` in budgeted turns (section 3.2). The
/// returned task owns the loop; dropping it stops the pump.
///
/// `after_turn` runs in the same `cx.update`, right after each turn's
/// groups were applied, so what it reads from the view models already holds
/// that turn's deltas. It also runs on a turn that applied nothing (a wake
/// from another source sharing the same [`Wake`]).
pub fn start_pump(
    models: &Entity<ViewModels>,
    deltas: Arc<SharedAccumulator>,
    wake: Arc<Wake>,
    mut after_turn: impl FnMut(&mut App) + 'static,
    cx: &mut App,
) -> Task<()> {
    let weak: WeakEntity<ViewModels> = models.downgrade();
    let pump = EventPump::new(
        Arc::new(AccumulatorSource(deltas)),
        wake,
        PumpBudget::default(),
    );
    let executor = cx.background_executor().clone();
    cx.spawn(async move |cx| {
        pump.run(
            |p| {
                let Some(models) = weak.upgrade() else {
                    return false;
                };
                cx.update(|cx| {
                    models.update(cx, |m, cx| {
                        p.turn(|g| {
                            m.apply_group(g, cx);
                        });
                    });
                    after_turn(cx);
                });
                true
            },
            move |d: Duration| executor.timer(d),
        )
        .await;
    })
}
