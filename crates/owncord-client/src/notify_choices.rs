//! The user's own notification choices per server: how much the server may
//! interrupt, a level per channel, and mutes with or without an end (D-232).
//! In memory, read without I/O, saved through an injected
//! [`NotifyChoicesSink`] as the other small documents are.
//!
//! Ported from J3vb/OwnCord (AGPL-3.0): `Client/src/lib/prefs/channelMutes.ts`,
//! `channelMuteExpiry.ts` and `notificationLevel.ts`. The level in force,
//! first one set wins:
//!
//! 1. the user's level for the channel, both louder and quieter;
//! 2. the user's level for the server;
//! 3. the global level, made quieter (never louder) by the admin's default
//!    for the channel, or for the server when the channel has none.
//!
//! A mute ends by itself: whether one still holds is decided against the
//! clock when it is asked, so a timer that never fires costs a stale row and
//! nothing else.

use std::collections::BTreeMap;
use std::sync::{Arc, PoisonError, RwLock, RwLockReadGuard};
use std::time::Duration;

use owncord_persist::{
    Document, MAX_NOTIFY_CHANNELS, MAX_NOTIFY_FIELD_BYTES, MAX_NOTIFY_SERVERS, NotifyChoicesFile,
    NotifyServerEntry,
};
use owncord_proto::ChannelId;
use owncord_proto::payloads::NotificationLevel;

use crate::notify::Level;

const MINUTE: Duration = Duration::from_secs(60);

/// How long a timed mute can last, shortest first.
pub const MUTE_LENGTHS: [Duration; 5] = [
    MINUTE.saturating_mul(15),
    MINUTE.saturating_mul(60),
    MINUTE.saturating_mul(3 * 60),
    MINUTE.saturating_mul(8 * 60),
    MINUTE.saturating_mul(24 * 60),
];

/// The longest a timed mute may have left; only a clock set back exceeds it.
const LONGEST_MS: i64 = 24 * 60 * 60 * 1_000;

/// A mute that holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mute {
    /// Its end in unix milliseconds; `None` until the user turns it off.
    pub until: Option<i64>,
}

impl Mute {
    fn stored(until: i64) -> Self {
        Self {
            until: (until > 0).then_some(until),
        }
    }

    fn holds(self, now: i64) -> bool {
        self.until.is_none_or(|end| now < end)
    }
}

/// The levels a server's admin set as defaults.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AdminLevels {
    /// For the server.
    pub server: NotificationLevel,
    /// For the channel asked about; `Unset` follows the server.
    pub channel: NotificationLevel,
}

impl AdminLevels {
    /// No defaults set.
    pub const NONE: Self = Self {
        server: NotificationLevel::Unset,
        channel: NotificationLevel::Unset,
    };

    fn in_force(self) -> Option<Level> {
        let named = |level| match level {
            NotificationLevel::Unset => None,
            NotificationLevel::All => Some(Level::All),
            NotificationLevel::Mentions => Some(Level::Mentions),
        };
        named(self.channel).or_else(|| named(self.server))
    }
}

/// The level the user gets without a choice of their own: the global one,
/// made quieter by the admin's default but never louder.
#[must_use]
pub fn default_level(global: Level, admin: AdminLevels) -> Level {
    admin.in_force().map_or(global, |a| a.min(global))
}

/// Receives every change as the whole document, to queue a disk write.
/// Called with the store's write lock held; it must not block or call back
/// into the store.
pub trait NotifyChoicesSink: Send + Sync + 'static {
    /// The choices changed.
    fn choices_changed(&self, file: &NotifyChoicesFile);
}

/// The choices of every server.
#[derive(Default)]
pub struct NotifyChoices {
    file: RwLock<NotifyChoicesFile>,
    sink: Option<Arc<dyn NotifyChoicesSink>>,
}

impl std::fmt::Debug for NotifyChoices {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NotifyChoices")
            .field("servers", &self.read().servers.len())
            .field("saved", &self.sink.is_some())
            .finish()
    }
}

impl NotifyChoices {
    /// The choices in `file`, saved through `sink`.
    #[must_use]
    pub fn new(file: NotifyChoicesFile, sink: Option<Arc<dyn NotifyChoicesSink>>) -> Self {
        Self {
            file: RwLock::new(file),
            sink,
        }
    }

    /// The user's level for `server`; `None` follows the global level.
    #[must_use]
    pub fn server_level(&self, server: &str) -> Option<Level> {
        let file = self.read();
        Level::parse(file.servers.get(server)?.level.as_deref()?)
    }

    /// Sets or clears it.
    pub fn set_server_level(&self, server: &str, level: Option<Level>) {
        self.change(server, |s| {
            s.level = level.map(|l| l.as_str().to_owned());
        });
    }

    /// The user's level for `channel` of `server`; `None` follows the
    /// server.
    #[must_use]
    pub fn channel_level(&self, server: &str, channel: ChannelId) -> Option<Level> {
        let file = self.read();
        Level::parse(file.servers.get(server)?.channels.get(&channel.get())?)
    }

    /// Sets or clears it.
    pub fn set_channel_level(&self, server: &str, channel: ChannelId, level: Option<Level>) {
        self.change(server, |s| {
            match level {
                Some(l) => s.channels.insert(channel.get(), l.as_str().to_owned()),
                None => s.channels.remove(&channel.get()),
            };
        });
    }

    /// The channels of `server` with a level of their own, by id.
    #[must_use]
    pub fn channel_levels(&self, server: &str) -> Vec<(ChannelId, Level)> {
        let file = self.read();
        let Some(s) = file.servers.get(server) else {
            return Vec::new();
        };
        s.channels
            .iter()
            .filter_map(|(id, l)| Some((ChannelId::new(*id)?, Level::parse(l)?)))
            .collect()
    }

    /// The level in force for `channel` (see the module docs).
    #[must_use]
    pub fn level(
        &self,
        server: &str,
        channel: ChannelId,
        global: Level,
        admin: AdminLevels,
    ) -> Level {
        self.channel_level(server, channel)
            .unwrap_or_else(|| self.inherited(server, global, admin))
    }

    /// The level a channel of `server` follows without one of its own.
    #[must_use]
    pub fn inherited(&self, server: &str, global: Level, admin: AdminLevels) -> Level {
        self.server_level(server)
            .unwrap_or_else(|| default_level(global, admin))
    }

    /// The mute of `channel` that holds at `now` (unix milliseconds).
    #[must_use]
    pub fn mute(&self, server: &str, channel: ChannelId, now: i64) -> Option<Mute> {
        let file = self.read();
        let until = *file.servers.get(server)?.muted.get(&channel.get())?;
        Some(Mute::stored(until)).filter(|m| m.holds(now))
    }

    /// Mutes `channel` from `now` for `length`, or until turned off; the
    /// latest choice wins.
    pub fn set_mute(&self, server: &str, channel: ChannelId, length: Option<Duration>, now: i64) {
        let until = length.map_or(0, |l| {
            let ms = i64::try_from(l.as_millis()).unwrap_or(LONGEST_MS);
            now.saturating_add(ms.clamp(1, LONGEST_MS)).max(1)
        });
        self.change(server, |s| {
            s.muted.insert(channel.get(), until);
        });
    }

    /// Ends the mute of `channel`, if it has one.
    pub fn unmute(&self, server: &str, channel: ChannelId) {
        self.change(server, |s| {
            s.muted.remove(&channel.get());
        });
    }

    /// The mutes of `server` that hold at `now`, by channel id.
    #[must_use]
    pub fn mutes(&self, server: &str, now: i64) -> Vec<(ChannelId, Mute)> {
        let file = self.read();
        let Some(s) = file.servers.get(server) else {
            return Vec::new();
        };
        s.muted
            .iter()
            .filter_map(|(id, until)| Some((ChannelId::new(*id)?, Mute::stored(*until))))
            .filter(|(_, m)| m.holds(now))
            .collect()
    }

    /// When the next timed mute ends, on any server; in the past for one
    /// that ended and that [`Self::end_mutes`] did not drop yet.
    #[must_use]
    pub fn next_end(&self) -> Option<i64> {
        let file = self.read();
        file.servers
            .values()
            .flat_map(|s| s.muted.values())
            .copied()
            .filter(|until| *until > 0)
            .min()
    }

    /// Drops the mutes that ended by `now`; returns whether there were any.
    /// One with more than a day left (the clock went back) is pulled in to a
    /// day from now, so a clock change never stretches a mute.
    pub fn end_mutes(&self, now: i64) -> bool {
        let latest = now.saturating_add(LONGEST_MS);
        let stale = |until: i64| until > 0 && (until <= now || until > latest);
        let any = self
            .read()
            .servers
            .values()
            .any(|s| s.muted.values().any(|u| stale(*u)));
        if !any {
            return false;
        }
        self.write(|file| {
            for s in file.servers.values_mut() {
                s.muted.retain(|_, until| *until == 0 || *until > now);
                for until in s.muted.values_mut() {
                    *until = (*until).min(latest);
                }
            }
        });
        true
    }

    /// Drops every choice for `server`: the user removed it.
    pub fn forget_server(&self, server: &str) {
        self.write(|file| {
            file.servers.remove(server);
        });
    }

    /// Takes over choices where the user made none here: a server's level,
    /// and each channel level and mute. Returns how many were taken.
    pub fn import(&self, from: &NotifyChoicesFile) -> usize {
        let mut taken = 0;
        let kept = self.write(|file| {
            for (key, theirs) in &from.servers {
                let ours = file.servers.entry(key.clone()).or_default();
                if ours.level.is_none() && theirs.level.is_some() {
                    ours.level.clone_from(&theirs.level);
                    taken += 1;
                }
                for (id, level) in &theirs.channels {
                    ours.channels.entry(*id).or_insert_with(|| {
                        taken += 1;
                        level.clone()
                    });
                }
                for (id, until) in &theirs.muted {
                    ours.muted.entry(*id).or_insert_with(|| {
                        taken += 1;
                        *until
                    });
                }
            }
        });
        if kept { taken } else { 0 }
    }

    fn change(&self, server: &str, f: impl FnOnce(&mut NotifyServerEntry)) {
        self.write(|file| {
            f(file.servers.entry(server.to_owned()).or_default());
        });
    }

    /// Changes the document and saves it. What would not fit the file (a
    /// server or a channel too many) is refused as a whole: `false`.
    fn write(&self, f: impl FnOnce(&mut NotifyChoicesFile)) -> bool {
        let mut file = self.file.write().unwrap_or_else(PoisonError::into_inner);
        let mut next = file.clone();
        f(&mut next);
        next.servers
            .retain(|_, s| *s != NotifyServerEntry::default());
        if next == *file {
            return true;
        }
        if !next.within_bounds() {
            tracing::warn!("too many notification choices; the change is not kept");
            return false;
        }
        *file = next;
        if let Some(sink) = &self.sink {
            sink.choices_changed(&file);
        }
        true
    }

    fn read(&self) -> RwLockReadGuard<'_, NotifyChoicesFile> {
        self.file.read().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The current client's saved choices (`notificationLevel:<host>`,
/// `channelNotificationLevels:<host>` and `mutedChannels:<host>`, `prefs` by
/// key without its prefix) under our server keys; `key_of` names a host's.
/// Malformed entries are left out, as that client reads them, and so are
/// mutes that ended by `now`.
#[must_use]
pub fn from_current_client(
    prefs: &BTreeMap<String, serde_json::Value>,
    key_of: impl Fn(&str) -> Option<String>,
    now: i64,
) -> NotifyChoicesFile {
    let mut file = NotifyChoicesFile::default();
    let id = |v: &serde_json::Value| v.as_i64().filter(|n| *n > 0);
    for (name, value) in prefs {
        let Some((what, host)) = name.split_once(':') else {
            continue;
        };
        let known = [
            "notificationLevel",
            "channelNotificationLevels",
            "mutedChannels",
        ];
        if !known.contains(&what) || file.servers.len() >= MAX_NOTIFY_SERVERS {
            continue;
        }
        let Some(key) = key_of(host).filter(|k| k.len() <= MAX_NOTIFY_FIELD_BYTES) else {
            continue;
        };
        let server = file.servers.entry(key).or_default();
        let level = |v: &serde_json::Value| Some(Level::parse(v.as_str()?)?.as_str().to_owned());
        match what {
            "notificationLevel" => server.level = level(value).or(server.level.take()),
            "channelNotificationLevels" => server.channels.extend(
                value
                    .as_object()
                    .into_iter()
                    .flatten()
                    .filter_map(|(id, l)| Some((id.parse().ok().filter(|n| *n > 0)?, level(l)?)))
                    .take(MAX_NOTIFY_CHANNELS),
            ),
            _ => server.muted.extend(
                value
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|entry| match id(entry) {
                        Some(forever) => Some((forever, 0)),
                        None => {
                            let until = entry.get("until")?.as_f64()? as i64;
                            (until > now).then_some((id(entry.get("id")?)?, until))
                        }
                    })
                    .take(MAX_NOTIFY_CHANNELS),
            ),
        }
    }
    file.servers
        .retain(|_, s| *s != NotifyServerEntry::default());
    file
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use serde_json::json;

    use super::*;

    const HOME: &str = "chat.example";
    const NOW: i64 = 1_800_000_000_000;
    const HOUR: i64 = 3_600_000;

    fn ch(n: i64) -> ChannelId {
        ChannelId::new(n).unwrap()
    }

    fn admin(server: NotificationLevel, channel: NotificationLevel) -> AdminLevels {
        AdminLevels { server, channel }
    }

    #[test]
    fn the_channel_beats_the_server_and_an_admin_default_only_makes_quieter() {
        use NotificationLevel as N;
        let c = NotifyChoices::default();
        let at = |global, admin| c.level(HOME, ch(7), global, admin);
        assert_eq!(at(Level::All, AdminLevels::NONE), Level::All);
        assert_eq!(
            at(Level::All, admin(N::Mentions, N::Unset)),
            Level::Mentions
        );
        assert_eq!(
            at(Level::Mentions, admin(N::All, N::Unset)),
            Level::Mentions
        );
        assert_eq!(at(Level::Nothing, admin(N::All, N::All)), Level::Nothing);
        // The channel's default stands before the server's.
        assert_eq!(at(Level::All, admin(N::Mentions, N::All)), Level::All);

        c.set_server_level(HOME, Some(Level::Nothing));
        assert_eq!(at(Level::All, admin(N::All, N::All)), Level::Nothing);
        c.set_channel_level(HOME, ch(7), Some(Level::All));
        assert_eq!(at(Level::Nothing, AdminLevels::NONE), Level::All);
        assert_eq!(
            c.level("other.example", ch(7), Level::Mentions, AdminLevels::NONE),
            Level::Mentions,
            "channel 7 of another server is another channel"
        );
        assert_eq!(c.channel_levels(HOME), [(ch(7), Level::All)]);
        c.set_channel_level(HOME, ch(7), None);
        c.set_server_level(HOME, None);
        assert!(c.read().servers.is_empty(), "nothing is left behind");
    }

    /// Edge case: a mute's end, and a clock that goes back under it.
    #[test]
    fn a_mute_ends_by_itself_and_a_clock_change_never_stretches_it() {
        let c = NotifyChoices::default();
        c.set_mute(HOME, ch(7), Some(MUTE_LENGTHS[1]), NOW);
        c.set_mute(HOME, ch(8), None, NOW);
        assert_eq!(
            c.mute(HOME, ch(7), NOW),
            Some(Mute {
                until: Some(NOW + HOUR)
            })
        );
        assert_eq!(c.next_end(), Some(NOW + HOUR));
        assert_eq!(c.mute(HOME, ch(7), NOW + HOUR), None, "without any timer");
        assert!(!c.end_mutes(NOW + HOUR - 1));
        assert!(c.end_mutes(NOW + HOUR));
        assert_eq!(c.mutes(HOME, NOW), [(ch(8), Mute { until: None })]);
        assert_eq!(c.next_end(), None);

        c.set_mute(HOME, ch(7), Some(MUTE_LENGTHS[4]), NOW);
        let back = NOW - 100 * HOUR;
        assert!(c.end_mutes(back));
        assert_eq!(c.next_end(), Some(back + 24 * HOUR));
        c.unmute(HOME, ch(7));
        c.unmute(HOME, ch(8));
        assert!(c.mutes(HOME, back).is_empty());
    }

    #[test]
    fn only_a_change_is_saved_and_one_too_many_is_refused() {
        #[derive(Default)]
        struct Saved(Mutex<Vec<NotifyChoicesFile>>);
        impl NotifyChoicesSink for Saved {
            fn choices_changed(&self, file: &NotifyChoicesFile) {
                self.0.lock().unwrap().push(file.clone());
            }
        }
        let saved = Arc::new(Saved::default());
        let c = NotifyChoices::new(NotifyChoicesFile::default(), Some(Arc::clone(&saved) as _));
        c.set_server_level(HOME, Some(Level::All));
        c.set_server_level(HOME, Some(Level::All));
        c.unmute(HOME, ch(1));
        assert_eq!(saved.0.lock().unwrap().len(), 1);
        for n in 1..=MAX_NOTIFY_CHANNELS + 1 {
            c.set_mute(HOME, ch(i64::try_from(n).unwrap()), None, NOW);
        }
        assert_eq!(c.mutes(HOME, NOW).len(), MAX_NOTIFY_CHANNELS);
    }

    #[test]
    fn the_current_clients_choices_come_over_where_none_are_made() {
        let prefs = BTreeMap::from([
            ("notificationLevel".to_owned(), json!("all")),
            ("notificationLevel:old.example".to_owned(), json!("nothing")),
            (
                "channelNotificationLevels:old.example".to_owned(),
                json!({"7": "all", "8": "loud", "-1": "all", "x": "all"}),
            ),
            (
                "mutedChannels:old.example".to_owned(),
                json!([3, {"id": 4, "until": NOW + HOUR}, {"id": 5, "until": NOW - 1}, 0, "6"]),
            ),
            ("mutedChannels:gone.example".to_owned(), json!([9])),
        ]);
        let key = |host: &str| (host == "old.example").then(|| HOME.to_owned());
        let found = from_current_client(&prefs, key, NOW);
        let c = NotifyChoices::default();
        c.set_channel_level(HOME, ch(7), Some(Level::Nothing));
        assert_eq!(c.import(&found), 3);
        assert_eq!(c.server_level(HOME), Some(Level::Nothing));
        assert_eq!(c.channel_levels(HOME), [(ch(7), Level::Nothing)]);
        let until = |end| Mute { until: end };
        assert_eq!(
            c.mutes(HOME, NOW),
            [(ch(3), until(None)), (ch(4), until(Some(NOW + HOUR)))]
        );
        assert_eq!(c.import(&found), 0, "once");
    }
}
