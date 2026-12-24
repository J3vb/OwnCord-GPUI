//! One delta group from the pump into the entities it changes.

use std::sync::Arc;

use gpui::App;
use owncord_client::types::{DeltaGroup, DeltaKind, WindowKey};

use super::{Applied, ViewModels};
use crate::navigator::GonePlace;

impl ViewModels {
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
        let holds = self.holds(session);
        let mut out = Applied::default();
        let mut touched: Vec<WindowKey> = Vec::new();
        // The participants are rebuilt once per group, when the roster, the
        // tree or the names they show changed.
        let mut voice = false;
        let mut names = false;
        let mut pins = false;
        let mut calls = false;
        let mut emoji_set = false;
        let mut sidebar = false;
        let mut chat = false;
        for delta in &group.deltas {
            match &delta.kind {
                DeltaKind::VoiceRosterChanged { roster, resyncs } => {
                    let known = self.rosters.entry(session).or_default();
                    known.set(session, Arc::clone(roster));
                    known.set_resyncs(*resyncs);
                    voice = true;
                    // Who is in a DM's call is part of what the DM shows.
                    calls = true;
                }
                DeltaKind::VoiceRoomsChanged { rooms } => {
                    self.rooms.insert(session, Arc::clone(rooms));
                    voice = true;
                }
                DeltaKind::CallsChanged { .. } => {
                    calls |= self.calls.update(cx, |c, _| c.apply(delta));
                }
                DeltaKind::ChannelTreeChanged { .. } | DeltaKind::ChannelRemoved { .. } => {
                    voice = true;
                    names = true;
                    chat = true;
                    match &delta.kind {
                        DeltaKind::ChannelTreeChanged { channels } => {
                            self.channels.insert(session, Arc::clone(channels));
                        }
                        DeltaKind::ChannelRemoved { channel } => {
                            if let Some(list) = self.channels.get_mut(&session) {
                                *list = list.iter().filter(|c| c.id != *channel).cloned().collect();
                            }
                        }
                        _ => {}
                    }
                    if holds {
                        out.tree |= self.shown_tree.update(cx, |t, _| t.apply(delta));
                    } else {
                        self.rest.entry(session).or_default().tree.apply(delta);
                    }
                    if let DeltaKind::ChannelRemoved { channel } = &delta.kind {
                        if holds {
                            self.windows.remove(&WindowKey(*channel));
                        }
                        self.drafts
                            .update(cx, |d, _| d.channel_removed(session, *channel));
                        out.activity |= self.activity.update(cx, |a, _| a.apply(delta));
                        let gone = match self.direct.read(cx).entry(session, *channel) {
                            Some(dm) if dm.row.is_group => GonePlace::Group,
                            Some(_) => GonePlace::Dm,
                            None => GonePlace::Channel,
                        };
                        // Leave the channel before observers of the tree
                        // look for it (the shell then opens the first one).
                        self.navigator.update(cx, |n, cx| {
                            if n.channel_removed(session, *channel, gone) {
                                cx.notify();
                            }
                        });
                    }
                }
                DeltaKind::CategoriesChanged { .. } => {
                    if holds {
                        out.tree |= self.shown_tree.update(cx, |t, _| t.apply(delta));
                    } else {
                        self.rest.entry(session).or_default().tree.apply(delta);
                    }
                }
                DeltaKind::ThreadsChanged { threads } => {
                    self.threads.update(cx, |t, cx| {
                        t.set(session, Arc::clone(threads));
                        cx.notify();
                    });
                    out.activity |= self.activity.update(cx, |a, _| a.apply(delta));
                }
                DeltaKind::PoliciesChanged { policies } => {
                    let cards = self.link_cards(session) != policies.link_cards;
                    // Whether a channel takes messages follows the first two,
                    // and whether it lists its threads the last.
                    let held = self.policies(session);
                    out.tree |= held.voice_text_chat != policies.voice_text_chat
                        || held.new_member_wait_until_ms != policies.new_member_wait_until_ms
                        || held.threads != policies.threads;
                    let followed = held.upload != policies.upload
                        || held.shows_games() != policies.shows_games()
                        || held.welcome != policies.welcome;
                    let level = held.notification_default;
                    chat |= held.voice_text_chat != policies.voice_text_chat;
                    self.policies.insert(session, Arc::clone(policies));
                    sidebar |= self.sidebar_pins.update(cx, |p, _| p.apply(delta));
                    // The composers follow the upload policy, the shared game
                    // whether the server shows one, the welcome bar its text.
                    if followed {
                        self.servers.update(cx, |_, cx| cx.notify());
                    }
                    if level != policies.notification_default {
                        self.notify_levels.update(cx, |_, cx| cx.notify());
                    }
                    // Embeds under messages follow the link-card switch.
                    if cards && holds {
                        for (key, w) in &self.windows {
                            w.update(cx, |w, _| w.redraw_all());
                            if !touched.contains(key) {
                                touched.push(*key);
                            }
                        }
                    }
                }
                DeltaKind::EmojiChanged { emoji } => {
                    self.emoji.insert(session, Arc::clone(emoji));
                    emoji_set = true;
                    // A shortcode in a message or a reaction turns into its
                    // picture, or back into text.
                    for (key, w) in &self.windows {
                        w.update(cx, |w, _| w.redraw_all());
                        if !touched.contains(key) {
                            touched.push(*key);
                        }
                    }
                }
                DeltaKind::StickersChanged { stickers } => {
                    self.stickers.insert(session, Arc::clone(stickers));
                    self.servers.update(cx, |_, cx| cx.notify());
                }
                DeltaKind::SidebarPinsChanged { .. } => {
                    sidebar |= self.sidebar_pins.update(cx, |p, _| p.apply(delta));
                }
                DeltaKind::ModerationChanged { .. } => {
                    self.moderation_signals.update(cx, |q, cx| {
                        if q.apply(delta) {
                            cx.notify();
                        }
                    });
                }
                DeltaKind::PinsChanged { channel } => {
                    self.pins.update(cx, |p, _| p.changed(session, *channel));
                    pins = true;
                }
                DeltaKind::SessionEnded => {
                    out.ended = true;
                    self.moderation_signals.update(cx, |q, _| q.apply(delta));
                    self.pins.update(cx, |p, _| p.session_ended(session));
                    sidebar |= self.sidebar_pins.update(cx, |p, _| p.apply(delta));
                    self.threads.update(cx, |t, cx| {
                        t.session_ended(session);
                        cx.notify();
                    });
                    self.policies.remove(&session);
                    self.emoji.remove(&session);
                    self.stickers.remove(&session);
                    self.channels.remove(&session);
                    voice |= self.rosters.remove(&session).is_some();
                    voice |= self.rooms.remove(&session).is_some();
                    calls |= self.calls.update(cx, |c, _| c.apply(delta));
                    self.voice.update(cx, |v, _| v.session_ended(session));
                    if holds {
                        self.held = None;
                        out.tree |= self.shown_tree.update(cx, |t, _| t.apply(delta));
                        out.members |= self.shown_members.update(cx, |m, _| m.apply(delta));
                    }
                    self.rest.remove(&session);
                    out.activity |= self.activity.update(cx, |a, _| a.apply(delta));
                    out.dms |= self.direct.update(cx, |d, _| d.apply(delta));
                    out.requests |= self.requests.update(cx, |r, _| r.apply(delta));
                    out.blocks |= self.blocks.update(cx, |b, _| b.apply(delta));
                    for (key, w) in self.windows.iter().filter(|_| holds) {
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
                    if holds {
                        let changed = self.shown_members.update(cx, |m, _| m.apply_later(delta));
                        out.members |= changed;
                        voice |= changed;
                    } else {
                        // Regrouped when the server is shown.
                        let changed = self
                            .rest
                            .entry(session)
                            .or_default()
                            .members
                            .apply_later(delta);
                        // The call view names these people.
                        voice |= changed
                            && (self.voice.read(cx).place()).is_some_and(|p| p.0 == session);
                    }
                }
                DeltaKind::UnreadChanged { .. }
                | DeltaKind::TypingChanged { .. }
                | DeltaKind::SlowModeStarted { .. } => {
                    out.activity |= self.activity.update(cx, |a, _| a.apply(delta));
                }
                DeltaKind::DmsChanged { .. } => {
                    out.activity |= self.activity.update(cx, |a, _| a.apply(delta));
                    out.dms |= self.direct.update(cx, |d, _| d.apply(delta));
                }
                DeltaKind::DmRequestsChanged { .. } | DeltaKind::DmInboxChanged { .. } => {
                    out.requests |= self.requests.update(cx, |r, _| r.apply(delta));
                }
                DeltaKind::BlocksChanged { .. } => {
                    out.blocks |= self.blocks.update(cx, |b, _| b.apply(delta));
                    if holds {
                        self.fold_blocked(session, &mut touched, cx);
                    }
                }
                kind => {
                    if let Some(key) = kind.window().filter(|_| holds) {
                        let w = self.window(key, cx);
                        if w.update(cx, |w, _| w.apply(delta)) && !touched.contains(&key) {
                            touched.push(key);
                        }
                    }
                }
            }
        }
        if names {
            self.set_channel_names(session, cx);
        }
        if calls {
            self.check_failed_ring(cx);
            self.calls.update(cx, |_, cx| cx.notify());
        }
        if chat {
            self.call_grid.update(cx, |_, cx| cx.notify());
            self.refresh_chat_shown(cx);
        }
        if pins {
            self.pins.update(cx, |_, cx| cx.notify());
        }
        if sidebar {
            self.sidebar_pins.update(cx, |_, cx| cx.notify());
        }
        if voice {
            out.tree |= self.refresh_voice(cx);
            self.refresh_call(cx);
            self.refresh_call_grid(cx);
        }
        // The tree's observers index the names rows show, emoji included.
        if out.tree || emoji_set {
            self.shown_tree.update(cx, |_, cx| cx.notify());
        }
        if out.members {
            self.shown_members.update(cx, |m, cx| {
                m.regroup();
                cx.notify();
            });
        }
        if out.dms {
            self.direct.update(cx, |_, cx| cx.notify());
        }
        if out.requests {
            self.requests.update(cx, |_, cx| cx.notify());
        }
        if out.blocks {
            self.blocks.update(cx, |_, cx| cx.notify());
        }
        if (out.dms || out.activity) && !out.ended {
            self.observe_dms(session, cx);
        }
        if out.activity {
            self.activity.update(cx, |_, cx| cx.notify());
        }
        // A channel's own default level may have changed with its row.
        if (out.activity || names) && !out.ended {
            self.refresh_unread(session, cx);
        }
        for key in &touched {
            if let Some(w) = self.windows.get(key) {
                w.update(cx, |_, cx| cx.notify());
            }
        }
        out.windows = touched.len();
        if out.ended {
            self.remember_ended(session);
            if holds {
                self.windows.clear();
            }
            self.drafts.update(cx, |d, _| d.session_ended(session));
            self.close_tab(session, cx);
            (self.on_ended)(session);
        }
        out
    }
}
