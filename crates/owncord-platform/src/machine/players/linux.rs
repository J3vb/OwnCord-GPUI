//! Linux: MPRIS. Every player owns a name `org.mpris.MediaPlayer2.<name>` on
//! the session bus. A player that does not answer is left out; when the whole
//! read takes too long there is no answer rather than a guess.
//!
//! After J3vb/OwnCord (AGPL-3.0)
//! `Client/src-tauri/src/media_activity/mpris_linux.rs`.

use std::collections::HashMap;
use std::time::Duration;

use zbus::zvariant::{OwnedValue, Value};
use zbus::{Connection, Message};

use super::{PlayingSong, within};

#[cfg(test)]
mod tests;

const NAMES: &str = "org.mpris.MediaPlayer2.";
/// `playerctld` says again what another player plays, under its own name.
const MIRROR: &str = "org.mpris.MediaPlayer2.playerctld";
const OBJECT: &str = "/org/mpris/MediaPlayer2";
const PLAYER: &str = "org.mpris.MediaPlayer2.Player";
const APP: &str = "org.mpris.MediaPlayer2";
const BUS: &str = "org.freedesktop.DBus";
const BUS_OBJECT: &str = "/org/freedesktop/DBus";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
/// The longest wait for one answer.
const CALL_TIMEOUT: Duration = Duration::from_millis(500);
/// The longest one read may take, over every player.
const DEADLINE: Duration = Duration::from_millis(1_500);

pub(super) async fn playing_songs(skip: fn(&str) -> bool) -> Option<Vec<PlayingSong>> {
    let read = async {
        let bus = Connection::session().await.ok()?;
        read(&bus, skip, std::process::id()).await
    };
    tokio::time::timeout(DEADLINE, read).await.ok()?
}

/// The players on `bus` that play, by name. `me` is this process.
async fn read(bus: &Connection, skip: fn(&str) -> bool, me: u32) -> Option<Vec<PlayingSong>> {
    let names = ask(bus, BUS, BUS_OBJECT, BUS, "ListNames", &()).await;
    let mut names: Vec<String> = names.ok()?.body().deserialize().ok()?;
    names.retain(|name| name.starts_with(NAMES) && name != MIRROR);
    names.sort();
    let mut songs = Vec::new();
    for name in &names {
        songs.extend(song(bus, name, skip, me).await);
    }
    Some(songs)
}

async fn song(
    bus: &Connection,
    name: &str,
    skip: fn(&str) -> bool,
    me: u32,
) -> Option<PlayingSong> {
    let player_id = player_id(name);
    if skip(&player_id) {
        return None;
    }
    let status = property(bus, name, PLAYER, "PlaybackStatus").await.ok()?;
    if text(&status) != Some("Playing") || is_mine(bus, name, me).await {
        return None;
    }
    let about = about(property(bus, name, PLAYER, "Metadata").await.ok()?);
    let position = match property(bus, name, PLAYER, "Position").await {
        Ok(position) => count(&position).unwrap_or(0) / 1_000,
        Err(NoAnswer::TimedOut) => return None,
        Err(NoAnswer::Refused) => 0,
    };
    let named = property(bus, name, APP, "Identity").await.ok();
    Some(PlayingSong {
        player_name: named
            .as_deref()
            .and_then(text)
            .map(|name| name.trim().to_owned())
            .filter(|name| !name.is_empty()),
        player_id,
        title: about.title,
        artist: about.artist,
        position_ms: within(position, about.duration_ms),
        duration_ms: about.duration_ms,
    })
}

/// A bus name as the same id on every run: a second window of a player gets a
/// new tail each time (`vlc.instance_1_123`).
fn player_id(bus_name: &str) -> String {
    let name = bus_name.strip_prefix(NAMES).unwrap_or(bus_name);
    match name.rsplit_once(".instance") {
        Some((head, _)) if !head.is_empty() => head.to_owned(),
        _ => name.to_owned(),
    }
}

/// Whether the name belongs to this process or a child of it: `YouTube`'s
/// player lives in a web process.
async fn is_mine(bus: &Connection, name: &str, me: u32) -> bool {
    let method = "GetConnectionUnixProcessID";
    let Ok(answer) = ask(bus, BUS, BUS_OBJECT, BUS, method, &(name,)).await else {
        return false;
    };
    let Ok(pid) = answer.body().deserialize::<u32>() else {
        return false;
    };
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat"));
    pid == me || stat.is_ok_and(|stat| parent(&stat) == Some(me))
}

/// Field 4 of a `stat` line. The name in field 2 may itself hold spaces and
/// brackets, so the fields count from the last `)`.
fn parent(stat: &str) -> Option<u32> {
    let after = stat.get(stat.rfind(')')? + 1..)?;
    after.split_whitespace().nth(1)?.parse().ok()
}

enum NoAnswer {
    TimedOut,
    Refused,
}

async fn property(
    bus: &Connection,
    name: &str,
    interface: &str,
    property: &str,
) -> Result<OwnedValue, NoAnswer> {
    let of = &(interface, property);
    ask(bus, name, OBJECT, PROPERTIES, "Get", of)
        .await?
        .body()
        .deserialize()
        .map_err(|_| NoAnswer::Refused)
}

async fn ask<B>(
    bus: &Connection,
    to: &str,
    path: &str,
    interface: &str,
    method: &str,
    body: &B,
) -> Result<Message, NoAnswer>
where
    B: zbus::export::serde::Serialize + zbus::zvariant::DynamicType + Sync,
{
    let call = bus.call_method(Some(to), path, Some(interface), method, body);
    match tokio::time::timeout(CALL_TIMEOUT, call).await {
        Ok(answer) => answer.map_err(|_| NoAnswer::Refused),
        Err(_) => Err(NoAnswer::TimedOut),
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
struct About {
    title: String,
    artist: String,
    duration_ms: u64,
}

/// The title, the artists (a list, or one text from a player that gets the type
/// wrong) and the length (microseconds in any number type) out of `Metadata`.
fn about(metadata: OwnedValue) -> About {
    let map: HashMap<String, OwnedValue> = metadata.try_into().unwrap_or_default();
    let title = map.get("xesam:title").and_then(|title| text(title));
    About {
        title: title.unwrap_or_default().trim().to_owned(),
        artist: map
            .get("xesam:artist")
            .map(|artist| artists(artist))
            .unwrap_or_default(),
        duration_ms: map
            .get("mpris:length")
            .and_then(|length| count(length))
            .map_or(0, |length| length / 1_000),
    }
}

fn artists(value: &Value<'_>) -> String {
    let names: Vec<&str> = match plain(value) {
        Value::Array(names) => names.iter().filter_map(text).collect(),
        one => text(one).into_iter().collect(),
    };
    let names = names.into_iter().map(str::trim).filter(|n| !n.is_empty());
    names.collect::<Vec<_>>().join(", ")
}

fn plain<'a, 'v>(value: &'a Value<'v>) -> &'a Value<'v> {
    match value {
        Value::Value(inner) => plain(inner),
        value => value,
    }
}

fn text<'a>(value: &'a Value<'_>) -> Option<&'a str> {
    match plain(value) {
        Value::Str(text) => Some(text.as_str()),
        _ => None,
    }
}

/// A number that is not negative, in whichever type the player used.
fn count(value: &Value<'_>) -> Option<u64> {
    match *plain(value) {
        Value::U8(n) => Some(n.into()),
        Value::U16(n) => Some(n.into()),
        Value::U32(n) => Some(n.into()),
        Value::U64(n) => Some(n),
        Value::I16(n) => u64::try_from(n).ok(),
        Value::I32(n) => u64::try_from(n).ok(),
        Value::I64(n) => u64::try_from(n).ok(),
        _ => None,
    }
}
