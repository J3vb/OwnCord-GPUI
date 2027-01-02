//! The right-click menus of the sidebar's channel and category rows (UI-36):
//! read, pin, mute, notification level, link and folding. Built at each opening,
//! so they show the state of that moment.
//!
//! What a menu offers is ported from J3vb/OwnCord (AGPL-3.0):
//! `Client/src/features/channels/sidebar/contextMenu.ts`, `categoryMenu.ts`
//! and `muteMenu.ts`.

use std::rc::Rc;

use gpui::{App, Entity, Render, SharedString, WeakEntity, Window};
use owncord_client::notify::Level;
use owncord_client::notify_choices::MUTE_LENGTHS;
use owncord_client::platform::{DeepLink, LinkHost};
use owncord_client::types::{
    ActionOutcome, ChannelId, ChannelKind, ChannelRow, SessionId, WsErrorCode,
};
use owncord_ui::dialog::present;
use owncord_ui::errors::refusal;
use owncord_ui::kit::{IconName, MenuItem};
use owncord_ui::{Key, OverlayHost, Text, Toast, ToastKind, UserText, toast};
use owncord_viewmodel::{GroupKey, NotifyLevels, ViewModels};

use super::content::BuildForumSettings;
use super::shell::ServerShell;
use crate::ChatActions;

/// Where a sidebar menu acts.
#[derive(Clone)]
pub(super) struct MenuSource {
    pub models: Entity<ViewModels>,
    pub chat: Rc<dyn ChatActions>,
    /// Where its dialogs open. A dialog keeps this source and the host keeps
    /// the dialog, so a strong one would hold both after the window closed.
    pub overlay: WeakEntity<OverlayHost>,
    pub session: SessionId,
    pub forum_settings: Option<BuildForumSettings>,
}

/// What a pin entry and its refusals say.
struct PinWords {
    pin: Key,
    unpin: Key,
    pin_failed: Key,
    unpin_failed: Key,
    full: Key,
}

const CHANNEL_PIN: PinWords = PinWords {
    pin: Key::MenuPinToTop,
    unpin: Key::MenuUnpinFromTop,
    pin_failed: Key::ChannelPinFailed,
    unpin_failed: Key::ChannelUnpinFailed,
    full: Key::ChannelPinFull,
};

const DM_PIN: PinWords = PinWords {
    pin: Key::DmPin,
    unpin: Key::DmUnpin,
    pin_failed: Key::DmPinFailed,
    unpin_failed: Key::DmUnpinFailed,
    full: Key::DmPinFull,
};

/// How a menu names a channel: "#general", or a voice channel's own name.
pub(super) fn target_name(row: &ChannelRow) -> String {
    if row.kind == ChannelKind::Voice {
        row.name.to_string()
    } else {
        format!("#{}", row.name)
    }
}

impl PinWords {
    /// What to say about `outcome`; `None` when the server did it.
    fn failure(&self, pinning: bool, outcome: Option<ActionOutcome>) -> Option<Key> {
        Some(match outcome {
            Some(ActionOutcome::Done) => return None,
            // The only reason the server gives for a pin it understands: the
            // list is full.
            Some(ActionOutcome::Refused(code)) if pinning => refusal(
                code,
                &[(WsErrorCode::BadRequest, self.full)],
                self.pin_failed,
            ),
            Some(ActionOutcome::Refused(code)) => refusal(code, &[], self.unpin_failed),
            _ if pinning => self.pin_failed,
            _ => self.unpin_failed,
        })
    }
}

fn level_label(level: Level) -> Key {
    match level {
        Level::All => Key::NotifyLevelAll,
        Level::Mentions => Key::NotifyLevelMentions,
        Level::Nothing => Key::NotifyLevelNothing,
    }
}

/// "For 15 Minutes", "For 1 Hour", "For 3 Hours".
fn length_label(minutes: u64) -> Text {
    match (minutes / 60, minutes) {
        (0, m) => Text::new(Key::MenuMuteMinutes).arg("count", m.to_string()),
        (1, _) => Text::new(Key::MenuMuteHour),
        (h, _) => Text::new(Key::MenuMuteHours).arg("count", h.to_string()),
    }
}

/// "Muted until 15:30", with the date when that is not today.
pub(super) fn until(models: &ViewModels, end: i64, cx: &App) -> Option<SharedString> {
    let (time, date) = models.times.read(cx).time_and_day(end, models.tz())?;
    Some(match date {
        None => Text::new(Key::MenuMutedUntil).arg("time", time).resolve(),
        Some(date) => Text::new(Key::MenuMutedUntilDate)
            .arg("date", date)
            .arg("time", time)
            .resolve(),
    })
}

/// Whether `channel`'s row shows a badge: a voice row draws only mentions.
fn has_badge(models: &ViewModels, session: SessionId, channel: ChannelId, cx: &App) -> bool {
    let (unread, mentions) = models.activity.read(cx).unread(session, channel);
    let voice = models
        .channel(session, channel)
        .is_some_and(|c| c.kind == ChannelKind::Voice);
    mentions > 0 || (unread > 0 && !voice)
}

impl MenuSource {
    /// Opens `dialog` over the window.
    pub(super) fn show<V: Render>(&self, dialog: &Entity<V>, window: &mut Window, cx: &mut App) {
        if let Some(host) = self.overlay.upgrade() {
            present(&host, dialog, window, cx);
        }
    }

    /// An entry that changes the user's choices for this server.
    fn choice(
        &self,
        label: Text,
        change: impl Fn(&mut NotifyLevels, &str, &mut gpui::Context<NotifyLevels>) + 'static,
    ) -> MenuItem {
        let (models, session) = (self.models.clone(), self.session);
        MenuItem::new(label, move |_, cx| {
            let m = models.read(cx);
            // The session ended while the menu was open: nothing to change.
            let Some(key) = m.server_key(session, cx).cloned() else {
                return;
            };
            let levels = m.notify_levels.clone();
            levels.update(cx, |l, cx| change(l, &key, cx));
        })
    }

    pub(super) fn mark_read(&self, label: Key, channels: Vec<ChannelId>) -> MenuItem {
        let (chat, session) = (Rc::clone(&self.chat), self.session);
        let none = channels.is_empty();
        MenuItem::new(Text::new(label), move |_, cx| {
            chat.mark_read(session, channels.clone(), cx);
        })
        .icon(IconName::CheckCheck)
        .disabled(none)
    }

    /// Pin, or Unpin; `None` on a server that keeps no pins. The list moves
    /// when the server says so; a refusal shows as a toast.
    fn pin(&self, channel: ChannelId, words: &'static PinWords, cx: &App) -> Option<MenuItem> {
        let pins = self.models.read(cx).sidebar_pins.read(cx);
        if !pins.supported(self.session) {
            return None;
        }
        let pinned = pins.is_pinned(self.session, channel);
        let (label, icon) = if pinned {
            (words.unpin, IconName::PinOff)
        } else {
            (words.pin, IconName::Pin)
        };
        let source = self.clone();
        let item = MenuItem::new(Text::new(label), move |_, cx| {
            source.set_pin(channel, !pinned, words, cx);
        });
        Some(item.icon(icon))
    }

    fn set_pin(&self, channel: ChannelId, pinned: bool, words: &'static PinWords, cx: &mut App) {
        let session = self.session;
        let answer = self.chat.set_sidebar_pin(session, channel, pinned, cx);
        let models = self.models.downgrade();
        cx.spawn(async move |cx| {
            let Some(why) = words.failure(pinned, answer.await) else {
                return;
            };
            cx.update(|cx| {
                // An answer for a server no longer on screen says nothing.
                let shown = models.upgrade().and_then(|m| {
                    let navigator = m.read(cx).navigator.clone();
                    navigator.read(cx).session()
                });
                if shown == Some(session) {
                    Toast::new(ToastKind::Error, Text::new(why)).show(cx);
                }
            });
        })
        .detach();
    }

    /// Mute with its lengths, or Unmute; `words` are the two labels.
    fn mute(&self, channel: ChannelId, words: (Key, Key), cx: &App) -> MenuItem {
        let m = self.models.read(cx);
        if let Some(mute) = m.muted(self.session, channel, cx) {
            return self
                .choice(Text::new(words.1), move |l, key, cx| {
                    l.unmute(key, channel, cx);
                })
                .icon(IconName::Bell)
                .detail(mute.until.and_then(|end| until(m, end, cx)));
        }
        let timed = MUTE_LENGTHS.into_iter().map(|length| {
            self.choice(length_label(length.as_secs() / 60), move |l, key, cx| {
                l.mute(key, channel, Some(length), cx);
            })
            .icon(IconName::Clock)
        });
        let forever = self
            .choice(Text::new(Key::MenuMuteForever), move |l, key, cx| {
                l.mute(key, channel, None, cx);
            })
            .icon(IconName::BellOff);
        MenuItem::submenu(Text::new(words.0), timed.chain([forever]).collect())
            .icon(IconName::BellOff)
    }

    fn levels(&self, channel: ChannelId, cx: &App) -> MenuItem {
        let m = self.models.read(cx);
        let own = m.server_key(self.session, cx).and_then(|key| {
            m.notify_levels
                .read(cx)
                .choices()
                .channel_level(key, channel)
        });
        let inherited = m.inherited_level(self.session, channel, cx);
        let follow = Text::new(Key::MenuNotifyDefault).arg(
            "level",
            Text::new(level_label(inherited)).resolve().to_string(),
        );
        let options = [
            None,
            Some(Level::All),
            Some(Level::Mentions),
            Some(Level::Nothing),
        ];
        let items = options
            .into_iter()
            .map(|level| {
                let label = level.map_or_else(|| follow.clone(), |l| Text::new(level_label(l)));
                self.choice(label, move |l, key, cx| {
                    l.set_channel_level(key, channel, level, cx);
                })
                .picked(own == level)
            })
            .collect();
        MenuItem::submenu(Text::new(Key::MenuNotifySettings), items).icon(IconName::Bell)
    }

    fn copy_link(&self, channel: ChannelId, cx: &App) -> MenuItem {
        let host = self
            .models
            .read(cx)
            .server_key(self.session, cx)
            .and_then(|key| LinkHost::new(key));
        let link = DeepLink::Channel { channel, host }.format_shared();
        MenuItem::new(Text::new(Key::MenuCopyLink), move |_, cx| {
            toast::copy(link.clone(), Key::ToastChannelLinkCopied, cx);
        })
        .icon(IconName::Link)
    }

    /// Open Chat of a voice channel that has a chat: a click on the row joins
    /// the call instead.
    fn open_chat(&self, channel: ChannelId, cx: &App) -> Option<MenuItem> {
        let m = self.models.read(cx);
        if !m.voice_chat_on(self.session, channel, cx) {
            return None;
        }
        let source = self.clone();
        let item = MenuItem::new(Text::new(Key::MenuOpenChat), move |_, cx| {
            let navigator = source.models.read(cx).navigator.clone();
            navigator.update(cx, |n, cx| {
                if n.open_channel(source.session, channel) {
                    cx.notify();
                }
            });
        });
        Some(item.icon(IconName::MessageSquare))
    }

    /// Purge Messages…, for who may delete what others wrote there.
    fn purge(&self, channel: ChannelId, name: SharedString) -> MenuItem {
        let source = self.clone();
        MenuItem::new(Text::new(Key::MenuPurge), move |window, cx| {
            let Some(overlay) = source.overlay.upgrade() else {
                return;
            };
            let (session, name) = (source.session, name.clone());
            source
                .chat
                .purge_messages(&overlay, session, channel, name, window, cx);
        })
        .icon(IconName::Trash)
        .danger()
    }

    /// The menu of `channel`'s row; empty when there is nothing to offer (a
    /// voice channel without a chat, on a server without pins).
    pub(super) fn channel(&self, channel: ChannelId, cx: &App) -> Vec<MenuItem> {
        let m = self.models.read(cx);
        let Some(row) = m.channel(self.session, channel) else {
            return Vec::new();
        };
        let badge = has_badge(m, self.session, channel, cx);
        let voice = row.kind == ChannelKind::Voice;
        let pin = self.pin(channel, &CHANNEL_PIN, cx);
        let mut manage = self.channel_steps(channel, cx);
        manage.extend(self.edit_room_item(channel, cx));
        manage.extend(self.edit_channel_item(channel, cx));
        manage.extend(self.delete_channel_item(channel, cx));
        let invite = self.invite_item(cx);
        let chat = (voice.then(|| self.open_chat(channel, cx))).flatten();
        let name = target_name(row);
        let unread = if badge { vec![channel] } else { Vec::new() };
        let mut items = vec![MenuItem::header(
            Text::new(Key::MenuChannel),
            UserText::new(name.clone()),
        )];
        items.extend(chat);
        // A forum has nothing of its own to read, only its posts do.
        if badge || !matches!(row.kind, ChannelKind::Voice | ChannelKind::Forum) {
            items.push(self.mark_read(Key::MenuMarkRead, unread));
        }
        items.extend(pin);
        if !voice {
            items.extend([
                self.mute(channel, (Key::MenuMute, Key::MenuUnmute), cx),
                self.levels(channel, cx),
                self.copy_link(channel, cx),
            ]);
            if row.can_delete_others == Some(true) {
                items.push(self.purge(channel, UserText::new(name).0));
            }
        }
        items.extend(invite);
        let copy_id = self.chat.developer_mode().then(|| {
            MenuItem::new(Text::new(Key::MenuCopyChannelId), move |_, cx| {
                toast::copy(channel.to_string(), Key::ToastChannelIdCopied, cx);
            })
            .icon(IconName::Copy)
        });
        for last in [manage, copy_id.into_iter().collect()] {
            if !last.is_empty() {
                // Never right under the heading.
                if items.len() > 1 {
                    items.push(MenuItem::separator());
                }
                items.extend(last);
            }
        }
        if items.len() == 1 {
            return Vec::new();
        }
        items
    }

    /// What a DM's menu offers before its own entries: Mark As Read while it
    /// is unread, the pin and the mute.
    pub(super) fn dm(&self, dm: ChannelId, cx: &App) -> Vec<MenuItem> {
        let unread = has_badge(self.models.read(cx), self.session, dm, cx);
        let read = unread.then(|| self.mark_read(Key::DmMarkRead, vec![dm]));
        let mute = self.mute(dm, (Key::DmMute, Key::DmUnmute), cx);
        let pin = self.pin(dm, &DM_PIN, cx);
        read.into_iter().chain(pin).chain([mute]).collect()
    }

    /// The menu of the category header `key`.
    pub(super) fn category(&self, key: &GroupKey, cx: &App) -> Vec<MenuItem> {
        let m = self.models.read(cx);
        let groups = m.sidebar_groups(self.session, cx);
        let Some(server) = m.server_key(self.session, cx) else {
            return Vec::new();
        };
        let own = groups.iter().filter(|g| g.key == *key);
        let unread = own
            .flat_map(|g| g.channels.iter().map(|c| c.id))
            .filter(|c| has_badge(m, self.session, *c, cx))
            .collect();
        let folded = m.layout.read(cx).folded(server, key);
        let fold = |label, keys: Vec<GroupKey>, folded, icon| {
            let source = self.clone();
            MenuItem::new(Text::new(label), move |_, cx| {
                source.set_folded(&keys, folded, cx);
            })
            .icon(icon)
        };
        let all: Vec<GroupKey> = groups.iter().map(|g| g.key.clone()).collect();
        let mut items = vec![
            self.mark_read(Key::MenuMarkCategoryRead, unread),
            if folded {
                fold(
                    Key::MenuExpandCategory,
                    vec![key.clone()],
                    false,
                    IconName::ChevronDown,
                )
            } else {
                fold(
                    Key::MenuCollapseCategory,
                    vec![key.clone()],
                    true,
                    IconName::ChevronUp,
                )
            },
            fold(
                Key::MenuCollapseAll,
                all.clone(),
                true,
                IconName::ChevronsDownUp,
            ),
            fold(Key::MenuExpandAll, all, false, IconName::ChevronsUpDown),
        ];
        items.extend(self.manage_category(key, cx));
        items
    }

    /// Folds or unfolds groups of the server, and remembers it.
    pub(super) fn set_folded(&self, keys: &[GroupKey], folded: bool, cx: &mut App) {
        let m = self.models.read(cx);
        let Some(server) = m.server_key(self.session, cx).cloned() else {
            return;
        };
        let layout = m.layout.clone();
        layout.update(cx, |l, cx| {
            if l.set_folded(&server, keys, folded) {
                cx.notify();
            }
        });
    }
}

impl ServerShell {
    pub(super) fn menu_source(&self, session: SessionId) -> MenuSource {
        MenuSource {
            models: self.models.clone(),
            chat: Rc::clone(&self.chat),
            overlay: self.overlay.downgrade(),
            session,
            forum_settings: self.contents.parts.forum_settings.clone(),
        }
    }

    /// Where its dialogs open (tests).
    pub fn overlay_host(&self) -> &Entity<OverlayHost> {
        &self.overlay
    }

    /// The menu of `channel`'s sidebar row (tests).
    pub fn channel_menu(&self, channel: ChannelId, cx: &App) -> Vec<MenuItem> {
        let session = self.models.read(cx).navigator.read(cx).session();
        session.map_or_else(Vec::new, |s| self.menu_source(s).channel(channel, cx))
    }

    /// The menu of the category header `key` (tests).
    pub fn category_menu(&self, key: &GroupKey, cx: &App) -> Vec<MenuItem> {
        let session = self.models.read(cx).navigator.read(cx).session();
        session.map_or_else(Vec::new, |s| self.menu_source(s).category(key, cx))
    }
}
