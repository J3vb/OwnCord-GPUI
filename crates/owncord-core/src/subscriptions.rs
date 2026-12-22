//! Subscriptions and freshness (section 4.8), derived from `VisiblePanes`
//! only (D-31).
//!
//! The server publishes channel events only to the focused channel and the
//! `thread_focus` slot; DMs always arrive. A window without a subscription
//! is stale; on refocus it paints from cache with a stale marker, is
//! revalidated, then marked live.

use owncord_proto::{ChannelId, SessionId};

use crate::delta::WindowKey;

/// What the user can see, published by the view-model `Navigator` over a
/// `watch` (section 4.7). Core derives focus, the thread slot and
/// freshness from this and nothing else.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct VisiblePanes {
    /// The session the panes belong to; other sessions ignore them.
    pub session_id: Option<SessionId>,
    /// Counts the times another session came on screen. The view drops its
    /// windows then, so a session shown again sends them again, also when
    /// it never saw that it was away.
    pub visit: u64,
    /// The main pane's channel.
    pub main_channel: Option<ChannelId>,
    /// The thread open in the side panel.
    pub thread: Option<ChannelId>,
    /// The DM conversation popup.
    pub open_dm: Option<ChannelId>,
    /// The window has keyboard focus.
    pub window_focused: bool,
    /// The main pane is scrolled to the bottom.
    pub main_at_bottom: bool,
    /// The DM popup is scrolled to the bottom.
    pub dm_at_bottom: bool,
    /// The thread panel is scrolled to the bottom.
    pub thread_at_bottom: bool,
}

/// One thing the session must do after a panes change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubAction {
    /// Send `channel_focus` with `read: false` for this channel.
    FocusChannel(ChannelId),
    /// Send `thread_focus` (`None` closes the slot).
    FocusThread(Option<ChannelId>),
    /// The window lost its subscription: mark it stale.
    MarkStale(WindowKey),
    /// The window became visible: open it if needed, paint from cache with a
    /// stale marker and revalidate it.
    Revalidate {
        /// The window.
        window: WindowKey,
        /// It is a DM (live without a focus).
        dm: bool,
    },
}

/// The subscription slots as last sent to the server.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Subscriptions {
    panes: VisiblePanes,
}

impl Subscriptions {
    /// No panes yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// The panes in effect.
    pub fn panes(&self) -> VisiblePanes {
        self.panes
    }

    /// Whether `window` has a live subscription now.
    pub fn is_live(&self, window: WindowKey) -> bool {
        let c = Some(window.0);
        self.panes.main_channel == c || self.panes.thread == c || self.panes.open_dm == c
    }

    /// Applies new panes. `connected` says whether focus frames can be sent
    /// now; when not, they are sent by [`Subscriptions::after_auth_ok`].
    /// Exactly one `channel_focus` per change of the main channel.
    pub fn update(&mut self, next: VisiblePanes, connected: bool) -> Vec<SubAction> {
        let prev = std::mem::replace(&mut self.panes, next);
        let mut out = Vec::new();
        if connected
            && next.main_channel != prev.main_channel
            && let Some(c) = next.main_channel
        {
            out.push(SubAction::FocusChannel(c));
        }
        if connected && next.thread != prev.thread {
            out.push(SubAction::FocusThread(next.thread));
        }
        for old in [prev.main_channel, prev.thread, prev.open_dm]
            .into_iter()
            .flatten()
        {
            let w = WindowKey(old);
            if !self.is_live(w) {
                out.push(SubAction::MarkStale(w));
            }
        }
        let was = |c: ChannelId| {
            next.visit == prev.visit
                && (prev.main_channel == Some(c)
                    || prev.thread == Some(c)
                    || prev.open_dm == Some(c))
        };
        for (c, dm) in [
            (next.main_channel, false),
            (next.thread, false),
            (next.open_dm, true),
        ] {
            if let Some(c) = c
                && !was(c)
            {
                out.push(SubAction::Revalidate {
                    window: WindowKey(c),
                    dm,
                });
            }
        }
        out
    }

    /// The focus frames to re-send after every `auth_ok`, in order (section
    /// 4.5 step 7): `channel_focus` for the main channel, then the thread
    /// slot, which the server does not carry across a reconnect.
    pub fn after_auth_ok(&self) -> Vec<SubAction> {
        let mut out = Vec::new();
        if let Some(c) = self.panes.main_channel {
            out.push(SubAction::FocusChannel(c));
        }
        if self.panes.thread.is_some() {
            out.push(SubAction::FocusThread(self.panes.thread));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(n: i64) -> ChannelId {
        ChannelId::new(n).unwrap()
    }

    #[test]
    fn one_focus_per_main_change_and_stale_on_leave() {
        let mut s = Subscriptions::new();
        let a = s.update(
            VisiblePanes {
                main_channel: Some(c(1)),
                ..VisiblePanes::default()
            },
            true,
        );
        assert_eq!(
            a,
            vec![
                SubAction::FocusChannel(c(1)),
                SubAction::Revalidate {
                    window: WindowKey(c(1)),
                    dm: false
                }
            ]
        );
        // Same main channel, other fields change: no second focus.
        let b = s.update(
            VisiblePanes {
                main_channel: Some(c(1)),
                window_focused: true,
                ..VisiblePanes::default()
            },
            true,
        );
        assert!(b.is_empty());
        let d = s.update(
            VisiblePanes {
                main_channel: Some(c(2)),
                ..VisiblePanes::default()
            },
            true,
        );
        assert!(d.contains(&SubAction::FocusChannel(c(2))));
        assert!(d.contains(&SubAction::MarkStale(WindowKey(c(1)))));
        assert!(s.is_live(WindowKey(c(2))));
        assert!(!s.is_live(WindowKey(c(1))));
    }

    #[test]
    fn a_new_visit_opens_the_same_panes_again_without_a_second_focus() {
        let mut s = Subscriptions::new();
        let panes = |visit| VisiblePanes {
            visit,
            main_channel: Some(c(1)),
            open_dm: Some(c(5)),
            ..VisiblePanes::default()
        };
        assert_eq!(s.update(panes(1), true).len(), 3);
        assert!(s.update(panes(1), true).is_empty());
        let open = |channel, dm| SubAction::Revalidate {
            window: WindowKey(c(channel)),
            dm,
        };
        assert_eq!(
            s.update(panes(2), true),
            vec![open(1, false), open(5, true)]
        );
    }

    #[test]
    fn offline_changes_are_sent_after_auth_ok_in_order() {
        let mut s = Subscriptions::new();
        let a = s.update(
            VisiblePanes {
                main_channel: Some(c(3)),
                thread: Some(c(9)),
                ..VisiblePanes::default()
            },
            false,
        );
        assert!(
            !a.iter()
                .any(|x| matches!(x, SubAction::FocusChannel(_) | SubAction::FocusThread(_)))
        );
        assert_eq!(
            s.after_auth_ok(),
            vec![
                SubAction::FocusChannel(c(3)),
                SubAction::FocusThread(Some(c(9)))
            ]
        );
    }

    #[test]
    fn closing_the_thread_sends_a_null_slot_and_marks_it_stale() {
        let mut s = Subscriptions::new();
        s.update(
            VisiblePanes {
                main_channel: Some(c(3)),
                thread: Some(c(9)),
                ..VisiblePanes::default()
            },
            true,
        );
        let a = s.update(
            VisiblePanes {
                main_channel: Some(c(3)),
                ..VisiblePanes::default()
            },
            true,
        );
        assert_eq!(
            a,
            vec![
                SubAction::FocusThread(None),
                SubAction::MarkStale(WindowKey(c(9)))
            ]
        );
    }
}
