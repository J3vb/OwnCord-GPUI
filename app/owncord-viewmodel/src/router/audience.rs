//! Who draws again when a view model changes (D-565). The sidebar, the
//! member list and whatever shows messages are drawn only on a change, so
//! each has to hear of everything it shows; and most of what changes, one of
//! them at most shows. [`ViewModels::audiences`] says, for each entity, what
//! each of them follows of it.

use std::sync::Arc;

use gpui::{App, Entity, EntityId, Subscription};
use owncord_client::types::SessionId;

use super::ViewModels;
use crate::call_grid::CallGrid;
use crate::direct::DirectMessages;
use crate::navigator::Navigator;
use crate::server_list::ServerList;
use crate::threads::ThreadList;
use crate::voice::VoiceCall;

/// Whose draws a change is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Audience {
    /// The left sidebar.
    Sidebar,
    /// The right member list, or the people of a group DM there.
    Members,
    /// The messages of a conversation, and the results of a search.
    Messages,
    /// A view that shows anything: every change counts.
    Everything,
}

type Asks<T> = Box<dyn FnMut(&T, Option<SessionId>) -> bool>;

/// Which changes of an entity count for one of them.
enum Takes<T> {
    /// All: it seldom changes, or nearly all of it shows.
    Every,
    /// None: nothing of it shows.
    Never,
    /// Those that change what this says of it, for the server on screen.
    Moved(Asks<T>),
}

use Takes::{Every, Never};

/// Counts a change of an entity only when `shows` answers something else than
/// before it. `shows` must name all that is drawn of the entity: what it
/// leaves out stays on screen as it was.
fn moved<T: 'static, M: PartialEq + 'static>(shows: fn(&T, Option<SessionId>) -> M) -> Takes<T> {
    let mut last = None;
    Takes::Moved(Box::new(move |entity, session| {
        let now = Some(shows(entity, session));
        let other = now != last;
        last = now;
        other
    }))
}

/// The view that follows, and what it is.
struct Follower {
    audience: Audience,
    view: EntityId,
    navigator: Entity<Navigator>,
}

type Start = Box<dyn FnOnce(&mut App) -> Subscription>;

impl Follower {
    /// What `entity` is to the sidebar, the members and the messages.
    fn on<T: 'static>(
        &self,
        entity: &Entity<T>,
        [sidebar, members, messages]: [Takes<T>; 3],
    ) -> Option<Start> {
        let takes = match self.audience {
            Audience::Sidebar => sidebar,
            Audience::Members => members,
            Audience::Messages => messages,
            Audience::Everything => Every,
        };
        let (entity, view) = (entity.clone(), self.view);
        match takes {
            Never => None,
            Every => Some(Box::new(move |cx| {
                cx.observe(&entity, move |_, cx| cx.notify(view))
            })),
            Takes::Moved(mut moved) => {
                let navigator = self.navigator.clone();
                Some(Box::new(move |cx| {
                    moved(entity.read(cx), navigator.read(cx).session());
                    cx.observe(&entity, move |entity, cx| {
                        if moved(entity.read(cx), navigator.read(cx).session()) {
                            cx.notify(view);
                        }
                    })
                }))
            }
        }
    }
}

impl ViewModels {
    /// Draws `view` again whenever something changed that `audience` shows,
    /// while the subscriptions live.
    pub fn follow(
        models: &Entity<Self>,
        audience: Audience,
        view: EntityId,
        cx: &mut App,
    ) -> Vec<Subscription> {
        let m = models.read(cx);
        let by = Follower {
            audience,
            view,
            navigator: m.navigator.clone(),
        };
        let mut start = m.audiences(&by);
        start.push(by.on(models, [Every, Every, Every]));
        let start = start.into_iter().flatten();
        start.map(|start| start(cx)).collect()
    }

    /// What the sidebar, the members and the messages, in this order, follow
    /// of each entity.
    fn audiences(&self, by: &Follower) -> Vec<Option<Start>> {
        // Named one by one, so a new entity does not compile until it has its
        // row. `Every` is the row to begin with: a part that is drawn too
        // often is slow, one that misses a change shows what is no longer so.
        let Self {
            servers,
            shown_tree,
            shown_members,
            activity,
            direct,
            requests,
            blocks,
            navigator,
            drafts,
            voice,
            calls,
            call_grid,
            pins,
            moderation_signals,
            sidebar_pins,
            threads,
            forum_choices,
            notify_levels,
            layout,
            recent_emoji,
            times,
            // Read when a conversation opens: nothing draws it.
            places: _,
            rosters: _,
            channels: _,
            rooms: _,
            policies: _,
            emoji: _,
            stickers: _,
            windows: _,
            held: _,
            shown: _,
            rest: _,
            _follow: _,
            tz: _,
            ended: _,
            floor: _,
            on_ended: _,
        } = self;
        // The unread counts are for the server tabs.
        let servers_but_counts = || moved(|s: &ServerList, _| s.without_counts());
        // Every message of a DM changes the list of them.
        let dm_people = || moved(|d: &DirectMessages, s| s.map(|s| d.people_rev(s)));
        let threads_here = || moved(|t: &ThreadList, s| s.map(|s| t.rev(s)));
        let call_place = || moved(|v: &VoiceCall, _| v.place());
        // The bar of whose music plays is in the voice panel.
        let heard = moved(|g: &CallGrid, _| g.hears().map(|p| (p.user, Arc::clone(&p.name))));
        vec![
            by.on(servers, std::array::from_fn(|_| servers_but_counts())),
            // Only the sidebar shows who speaks.
            by.on(
                shown_tree,
                [
                    Every,
                    moved(|t, _| (t.rows_rev(), t.places_rev())),
                    moved(|t, _| t.rows_rev()),
                ],
            ),
            // Only the member list shows who is present; the sidebar counts.
            by.on(
                shown_members,
                [
                    moved(|m, _| (m.rows_rev(), m.online())),
                    Every,
                    moved(|m, _| m.rows_rev()),
                ],
            ),
            // Typing, read pointers and other servers show elsewhere.
            by.on(
                activity,
                [moved(|a, s| s.map(|s| a.counts_rev(s))), Never, Never],
            ),
            by.on(direct, [Never, dm_people(), dm_people()]),
            by.on(requests, [Every, Every, Every]),
            by.on(blocks, [Every, Every, Every]),
            by.on(navigator, [Every, Every, Every]),
            by.on(drafts, [Every, Every, Every]),
            // The figures and the buttons of the call are views of their own.
            by.on(voice, std::array::from_fn(|_| call_place())),
            by.on(calls, [Never, Never, Never]),
            by.on(call_grid, [heard, Never, Never]),
            by.on(pins, [Every, Every, Every]),
            by.on(moderation_signals, [Every, Every, Every]),
            by.on(sidebar_pins, [Every, Every, Every]),
            by.on(threads, [threads_here(), Never, threads_here()]),
            by.on(forum_choices, [Every, Every, Every]),
            by.on(notify_levels, [Every, Every, Every]),
            by.on(layout, [Every, Every, Every]),
            by.on(recent_emoji, [Every, Every, Every]),
            by.on(times, [Every, Every, Every]),
        ]
    }
}
