//! The held call: its panel, its grid, its window, the ringing of direct-message
//! calls, and mute and deafen.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use gpui::App;
use owncord_client::types::{
    CallStatus, CameraState, ChannelId, ChannelKind, SessionId, SoundShareState, UserId,
    voice_chat_on,
};

use super::{ViewModels, ended};
use crate::call::channel::{VoiceModeration, voice_moderation};
use crate::call::controls::{Moderation, VoiceControl};
use crate::call::dm_calls::DmCallView;
use crate::call::grid::{CallPerson, CallViewChoices};
use crate::call::room_info::{RoomInfo, room_info};
use crate::channels::voice_doing;
use crate::people::members::MemberList;

impl ViewModels {
    /// Rebuilds the tree's voice participants from its session's roster,
    /// the member names and who speaks in the held call; a session with no
    /// roster has nobody in voice. Returns whether the tree changed (the
    /// caller notifies).
    pub(super) fn refresh_voice(&mut self, cx: &mut App) -> bool {
        let Some(session) = self.shown_tree.read(cx).session() else {
            return false;
        };
        let people = match self.rosters.get(&session) {
            Some(roster) => {
                let members = self.shown_members.read(cx);
                let known = members.session() == Some(session);
                let name = |u: UserId| {
                    known
                        .then(|| members.members().iter().find(|m| m.user == u))
                        .flatten()
                        .map(|m| Arc::clone(&m.name))
                };
                let speaking = self.voice.read(cx).speaking(session);
                let mut people = roster.participants(name, &speaking);
                if known {
                    voice_doing::fill(&mut people, members.members());
                }
                let identity = self.voice.read(cx).identity(session);
                let me = self.me(session, cx);
                if let Some(here) = identity.channel().and_then(|c| people.get_mut(&c)) {
                    let playing = self.playing(session, cx);
                    let heard = self.call_grid.read(cx).hears_in(session);
                    for p in here {
                        p.music = playing.contains(&p.user);
                        p.heard = p.music && heard == Some(p.user);
                        p.shield = identity.shield(p.user, me);
                    }
                }
                people
            }
            None => HashMap::new(),
        };
        let rooms = self.rooms.get(&session).cloned().unwrap_or_default();
        self.shown_tree
            .update(cx, |t, _| t.set_voice(people) | t.set_voice_rooms(rooms))
    }

    /// Keeps `session`'s voice channel names and AFK channels for the panel.
    pub(super) fn set_channel_names(&mut self, session: SessionId, cx: &mut App) {
        let Some(tree) = self.tree_of(session, cx) else {
            return;
        };
        let names: HashMap<ChannelId, Arc<str>> = tree
            .groups()
            .iter()
            .flat_map(|g| g.channels.iter())
            .filter(|c| c.kind == ChannelKind::Voice)
            .map(|c| (c.id, Arc::clone(&c.name)))
            .collect();
        let afk = tree
            .groups()
            .iter()
            .flat_map(|g| g.channels.iter())
            .filter(|c| c.kind == ChannelKind::Voice && c.voice.afk)
            .map(|c| c.id)
            .collect();
        self.voice.update(cx, |v, cx| {
            if v.set_channel_names(session, names) | v.set_afk_channels(session, afk) {
                cx.notify();
            }
        });
    }

    /// Takes a moderator's mute or deafen of the user, and who else is in
    /// the call, from the call's session roster.
    pub(super) fn refresh_call(&mut self, cx: &mut App) {
        let moderation = self.moderation_now(cx);
        let place = self.voice.read(cx).view().place;
        let (me, (others, resyncs), sharing) = place
            .and_then(|(session, channel)| {
                let me = self.me(session, cx);
                let roster = self.rosters.get(&session)?;
                Some((me, roster.others(channel, me), roster.sharing(channel)))
            })
            .unwrap_or_default();
        self.voice.update(cx, |v, cx| {
            if v.set_moderation(moderation)
                | v.set_others(others, resyncs)
                | v.set_sharing(sharing, me)
            {
                cx.notify();
            }
        });
    }

    fn moderation_now(&self, cx: &App) -> Moderation {
        let CallStatus::Held { owner, .. } = self.voice.read(cx).status() else {
            return Moderation::default();
        };
        let Some(roster) = self.rosters.get(&owner.session_id) else {
            return Moderation::default();
        };
        self.me(owner.session_id, cx)
            .and_then(|me| roster.row(me))
            .filter(|r| r.channel_id == owner.channel)
            .map_or_else(Moderation::default, |r| Moderation {
                muted: r.server_muted,
                deafened: r.server_deafened,
            })
    }

    /// Takes the client's call status at `now`: the voice panel and the
    /// speaking rings follow it. The tree is rebuilt only when a ring
    /// changes.
    pub fn set_call_status(&mut self, status: CallStatus, now: Instant, cx: &mut App) {
        // The rings and shields of the channel tree.
        let marks = |m: &Self, cx: &App| {
            let voice = m.voice.read(cx);
            let of = |s| (voice.speaking(s), voice.identity(s), m.playing(s, cx));
            m.shown_tree.read(cx).session().map(of)
        };
        let before = marks(self, cx);
        if self.voice.update(cx, |v, _| v.set_status(status, now)) {
            self.voice.update(cx, |_, cx| cx.notify());
        }
        self.check_failed_ring(cx);
        if marks(self, cx) != before && self.refresh_voice(cx) {
            self.shown_tree.update(cx, |_, cx| cx.notify());
        }
        self.refresh_call(cx);
        self.refresh_call_grid(cx);
    }

    /// Who shares music in the held call when it is `session`'s, the user too.
    fn playing(&self, session: SessionId, cx: &App) -> Vec<UserId> {
        let voice = self.voice.read(cx);
        let mut playing = voice.music_sharers(session);
        if voice.music() == SoundShareState::On && voice.place().is_some_and(|p| p.0 == session) {
            playing.extend(self.me(session, cx));
        }
        playing
    }

    /// Whether the call of `channel` on `session` has a text chat: a DM's
    /// always, a voice channel's by its own setting or the server's.
    pub fn voice_chat_on(&self, session: SessionId, channel: ChannelId, cx: &App) -> bool {
        if self.direct.read(cx).is_dm(session, channel) {
            return true;
        }
        let row = self.channel(session, channel);
        row.is_some_and(|c| voice_chat_on(c, &self.policies(session)))
    }

    /// Takes who is in the call, and what of them, into the call view. The
    /// user's own camera and microphone are as this client has them: the
    /// server's row comes later.
    pub(super) fn refresh_call_grid(&self, cx: &mut App) {
        let voice = self.voice.read(cx);
        let place = voice.place();
        let own_camera = voice.camera() != CameraState::Off;
        let people = place.map_or_else(Vec::new, |(session, channel)| {
            let me = self.me(session, cx);
            let speaking = voice.speaking(session);
            let playing = self.playing(session, cx);
            let (controls, moderation) = (voice.controls(), voice.moderation());
            let members = self.members_of(session, cx).map(MemberList::members);
            let name = |u: UserId| members?.iter().find(|m| m.user == u);
            let roster = self.rosters.get(&session);
            let rows = roster.map(|r| r.rows_in(channel)).unwrap_or_default();
            rows.into_iter()
                .map(|r| {
                    let own = me == Some(r.user_id);
                    CallPerson {
                        user: r.user_id,
                        name: name(r.user_id).map_or_else(|| Arc::from(""), |m| m.name.clone()),
                        avatar: name(r.user_id).and_then(|m| m.row.avatar.clone()),
                        me: own,
                        speaking: speaking.contains(&r.user_id),
                        muted: if own {
                            controls.muted() || moderation.muted
                        } else {
                            r.muted || r.server_muted
                        },
                        deafened: if own {
                            controls.deafened() || moderation.deafened
                        } else {
                            r.deafened || r.server_deafened
                        },
                        camera: if own { own_camera } else { r.camera },
                        live: r.screenshare,
                        music: playing.contains(&r.user_id),
                    }
                })
                .collect()
        });
        let others = voice.others_watching();
        let was = self.call_grid.read(cx).place();
        let ended = self.call_grid.update(cx, |g, cx| {
            let before = g.endings();
            if g.set_people(place, people) | g.set_others(others) {
                cx.notify();
            }
            before + 1..=g.endings()
        });
        for number in ended {
            ended::let_go(self.call_grid.downgrade(), number, cx);
        }
        if was != place {
            self.follow_call(was, place, cx);
        }
        self.refresh_chat_shown(cx);
    }

    /// Whether the main pane shows a chat now: always, but beside a call
    /// only where the server gives the channel one and the user wants it.
    pub fn chat_shown(&self, cx: &App) -> bool {
        let Some((session, channel)) = self.voice.read(cx).place() else {
            return true;
        };
        !self.call_open(cx)
            || (self.call_grid.read(cx).choices().chat && self.voice_chat_on(session, channel, cx))
    }

    /// Nothing is being read in a chat that does not show.
    pub fn refresh_chat_shown(&self, cx: &mut App) {
        let hidden = !self.chat_shown(cx);
        self.navigator.update(cx, |n, cx| {
            if n.set_chat_hidden(hidden) {
                cx.notify();
            }
        });
    }

    /// Sets the View menu's choices, as the settings have them.
    pub fn set_call_choices(&self, choices: CallViewChoices, cx: &mut App) {
        self.call_grid.update(cx, |g, cx| {
            if g.set_choices(choices) {
                cx.notify();
            }
        });
        self.refresh_chat_shown(cx);
    }

    /// The call went from one channel to another, or ended, while the main
    /// pane showed it: the pane goes with it. A call that ended leaves the
    /// channel's chat, when it has one.
    fn follow_call(
        &self,
        was: Option<(SessionId, ChannelId)>,
        now: Option<(SessionId, ChannelId)>,
        cx: &mut App,
    ) {
        let Some((session, channel)) = was else {
            return;
        };
        if self.direct.read(cx).is_dm(session, channel) {
            return; // The pane shows the conversation, call or not.
        }
        let chat = self.voice_chat_on(session, channel, cx);
        self.navigator.update(cx, |n, cx| {
            if n.session() != Some(session) && !chat {
                n.call_ended_elsewhere(session, channel);
            }
            if n.session() != Some(session) || n.main_channel() != Some(channel) {
                return;
            }
            let changed = match now {
                Some((s, next)) if s == session => n.move_call_view(session, next),
                _ if chat => false,
                _ => n.leave_call_view(),
            };
            if changed {
                cx.notify();
            }
        });
    }

    /// Moves the whole call to a window of its own, or back into the main
    /// pane. Meanwhile the pane has the channel's chat, or the channel from
    /// before when there is none.
    pub fn pop_out_call(&self, out: bool, cx: &mut App) {
        let shown = self.call_open(cx);
        if !self.call_grid.update(cx, |g, _| g.set_out(out)) {
            return;
        }
        if out && shown {
            let place = self.voice.read(cx).place();
            self.follow_call(place, None, cx);
        } else if !out {
            self.open_call(cx);
        }
        self.refresh_chat_shown(cx);
        self.call_grid.update(cx, |_, cx| cx.notify());
    }

    /// The call's window was closed: the call goes back to the main pane,
    /// which opens it only while its server is the one on screen.
    pub fn call_window_closed(&self, cx: &mut App) {
        let here = self.voice.read(cx).place().map(|(s, _)| s);
        if here == self.navigator.read(cx).session() {
            self.pop_out_call(false, cx);
        } else if self.call_grid.update(cx, |g, _| g.set_out(false)) {
            self.refresh_chat_shown(cx);
            self.call_grid.update(cx, |_, cx| cx.notify());
        }
    }

    /// Opens the call in the main pane, or brings its own window to the
    /// front. Does nothing without one.
    pub fn open_call(&self, cx: &mut App) {
        let Some((session, channel)) = self.voice.read(cx).place() else {
            return;
        };
        if self.call_grid.read(cx).out() {
            self.call_grid.update(cx, |g, cx| {
                g.raise();
                cx.notify();
            });
            // Only its chat is left to show here.
            if !self.voice_chat_on(session, channel, cx) {
                return;
            }
        }
        self.navigator.update(cx, |n, cx| {
            if n.open_channel(session, channel) {
                cx.notify();
            }
        });
    }

    /// Whether the main pane shows the call. One of a DM does so only while
    /// somebody shows video or shares music: without, the DM's own call panel
    /// has it (UI-63).
    pub fn call_open(&self, cx: &App) -> bool {
        let n = self.navigator.read(cx);
        let Some((session, channel)) = n.session().zip(n.main_channel()) else {
            return false;
        };
        let grid = self.call_grid.read(cx);
        !grid.out()
            && self.voice.read(cx).place() == Some((session, channel))
            && (grid.anything_shared() || !self.direct.read(cx).is_dm(session, channel))
    }

    /// Forgets a ring that never went out once the user left that call or
    /// somebody came.
    pub(super) fn check_failed_ring(&self, cx: &mut App) {
        let Some((session, dm)) = self.calls.read(cx).failed() else {
            return;
        };
        let alone = matches!(
            self.dm_call(session, dm, cx),
            DmCallView::Unanswered(_) | DmCallView::Outgoing { .. }
        );
        if !alone {
            self.calls.update(cx, |c, _| c.forget_failed());
        }
    }

    /// What the DM `channel` of `session` shows of its call.
    pub fn dm_call(&self, session: SessionId, channel: ChannelId, cx: &App) -> DmCallView {
        let direct = self.direct.read(cx);
        let Some(dm) = direct.entry(session, channel) else {
            return DmCallView::None;
        };
        self.calls.read(cx).view(
            session,
            &dm.row,
            self.me(session, cx),
            self.rosters.get(&session),
            self.voice.read(cx).status(),
        )
    }

    /// `user`'s row in the voice channels of `session`.
    pub fn voice_row(
        &self,
        session: SessionId,
        user: UserId,
    ) -> Option<&owncord_client::types::VoiceStateRow> {
        self.rosters.get(&session)?.row(user)
    }

    /// The Room Info block: the voice channel the user is in, while the tree
    /// shows its server.
    pub fn room_info(&self, cx: &App) -> Option<RoomInfo> {
        let voice = self.voice.read(cx);
        let session = voice.place()?.0;
        let roster = self.rosters.get(&session)?;
        room_info(
            self.shown_tree.read(cx),
            roster,
            voice,
            self.me(session, cx),
        )
    }

    /// What the user may do to `user` in the voice channel they are in on
    /// the server whose tree shows.
    pub fn voice_moderation(&self, user: UserId, cx: &App) -> VoiceModeration {
        let tree = self.shown_tree.read(cx);
        tree.session()
            .and_then(|s| self.rosters.get(&s))
            .and_then(|r| r.row(user))
            .map(|row| voice_moderation(tree, row))
            .unwrap_or_default()
    }

    /// A moderator's mute or deafen of the user in the held call, from the
    /// server's row.
    pub fn moderation(&self, cx: &App) -> Moderation {
        self.voice.read(cx).moderation()
    }

    /// The user bar's mic button at `now`: the controls to send, in order.
    /// A press over the toggle budget, or on a microphone that is not the
    /// user's to open, does nothing.
    pub fn toggle_mute(&mut self, now: Instant, cx: &mut App) -> Vec<VoiceControl> {
        let out = self.voice.update(cx, |v, cx| {
            let moderation = v.moderation();
            if v.own_mic().locked() || !v.allow_toggle(now) {
                return Vec::new();
            }
            let out = v.controls_mut().toggle_mute(moderation);
            cx.notify();
            out
        });
        self.refresh_call_grid(cx);
        out
    }

    /// The user bar's deafen button at `now`: the controls to send, in
    /// order. A press over the toggle budget does nothing.
    pub fn toggle_deafen(&mut self, now: Instant, cx: &mut App) -> Vec<VoiceControl> {
        let out = self.voice.update(cx, |v, cx| {
            let moderation = v.moderation();
            if moderation.deafened || !v.allow_toggle(now) {
                return Vec::new();
            }
            let out = v.controls_mut().toggle_deafen(moderation);
            cx.notify();
            out
        });
        self.refresh_call_grid(cx);
        out
    }
}
