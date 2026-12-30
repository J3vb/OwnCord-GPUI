//! When a clip ends without a press: with the last list that shows its
//! conversation, with its message, and with its session.

use gpui::{App, Context, Entity, Subscription};
use owncord_client::types::{ChannelId, SessionId};
use owncord_ui::MessageList;
use owncord_viewmodel::MessageWindow;

use super::{ClipPlayer, Clips, Current, Posters};

impl Current {
    fn shown_at(&self) -> Option<(SessionId, ChannelId)> {
        self.place.map(|(channel, _)| (self.key.0, channel))
    }

    /// Whether its message, of the conversation `at`, was deleted.
    fn is_gone(&self, at: (SessionId, ChannelId), window: &MessageWindow) -> bool {
        self.shown_at() == Some(at) && self.place.is_some_and(|(_, m)| window.was_deleted(m))
    }
}

impl ClipPlayer {
    /// A list that showed `channel` is gone: the last one stops its clip.
    fn leave(&mut self, at: (SessionId, ChannelId), cx: &mut Context<Self>) {
        let left = self.shown.get(&at).map_or(0, |n| n.saturating_sub(1));
        if left > 0 {
            self.shown.insert(at, left);
            return;
        }
        self.shown.remove(&at);
        if self.current.as_ref().and_then(Current::shown_at) == Some(at) {
            self.stop(cx);
            cx.notify();
        }
        self.left.retain(|_, c| c.shown_at() != Some(at));
    }

    fn end_session(&mut self, session: SessionId, cx: &mut Context<Self>) {
        if self.current.as_ref().is_some_and(|c| c.key.0 == session) {
            self.stop(cx);
        }
        self.left.retain(|k, _| k.0 != session);
        self.failed.retain(|k, _| k.0 != session);
        self.marks.retain(|k, _| k.0 != session);
    }
}

impl Clips {
    /// What to call when a session ends: its clip stops and its failures
    /// are forgotten. Runs later on the UI thread, so it may be called
    /// while the app is borrowed.
    pub fn session_ender(cx: &App) -> impl Fn(SessionId) + use<> {
        let app = cx.to_async();
        move |session| {
            app.spawn(async move |cx| {
                cx.update(|cx| {
                    Posters::end_session(session, cx);
                    if let Some(player) = Self::player(cx) {
                        player.update(cx, |p, cx| {
                            p.end_session(session, cx);
                            cx.notify();
                        });
                    }
                });
            })
            .detach();
        }
    }

    /// Redraws `list`, which shows `channel` of `session`, as its clips play.
    /// A clip of the conversation stops when the last list that shows it
    /// lets go of these, or when its message is deleted.
    pub fn follow_rows<T: 'static>(
        list: &Entity<MessageList>,
        (session, channel): (SessionId, ChannelId),
        cx: &mut Context<T>,
    ) -> Vec<Subscription> {
        let Some(player) = Self::player(cx) else {
            return Vec::new();
        };
        let at = (session, channel);
        player.update(cx, |p, _| *p.shown.entry(at).or_default() += 1);
        let posters = Posters::entity(cx);
        let window = list.read(cx).window().clone();
        let redraw = list.downgrade();
        let (rows, app, weak) = (player.clone(), cx.to_async(), player.downgrade());
        let mut follows = vec![
            cx.observe(&player, move |_, _, cx| {
                drop(redraw.update(cx, |_, cx| cx.notify()));
            }),
            cx.observe(&window, move |_, window, cx| {
                let player = rows.read(cx);
                let mut played = player.current.iter().chain(player.left.values());
                let gone = played.any(|c| c.is_gone(at, window.read(cx)));
                if gone {
                    let window = window.clone();
                    rows.update(cx, |p, cx| {
                        if p.current
                            .as_ref()
                            .is_some_and(|c| c.is_gone(at, window.read(cx)))
                        {
                            p.stop(cx);
                        }
                        p.left.retain(|_, c| !c.is_gone(at, window.read(cx)));
                        cx.notify();
                    });
                }
            }),
            // Later: a list for the same conversation may take its place now.
            Subscription::new(move || {
                app.spawn(async move |cx| weak.update(cx, |p, cx| p.leave(at, cx)))
                    .detach();
            }),
        ];
        follows.extend(posters.map(|posters| {
            let redraw = list.downgrade();
            // The card of a video takes its shape.
            cx.observe(&posters, move |_, _, cx| {
                drop(redraw.update(cx, MessageList::remeasure_all));
            })
        }));
        follows
    }
}
