#![expect(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]

use std::sync::Arc;

use futures_util::StreamExt as _;
use zbus::MessageStream;
use zbus::message::Type;

use super::*;

const SPOTIFY: &str = "org.mpris.MediaPlayer2.spotify";

fn metadata(entries: &[(&str, Value<'_>)]) -> OwnedValue {
    let map: HashMap<String, Value<'_>> = entries
        .iter()
        .map(|(key, value)| ((*key).to_owned(), value.try_clone().unwrap()))
        .collect();
    Value::from(map).try_into().unwrap()
}

fn song_of(title: &str) -> OwnedValue {
    metadata(&[
        ("xesam:title", title.into()),
        ("xesam:artist", vec!["Band", "Guest"].into()),
        ("mpris:length", 215_500_000_i64.into()),
    ])
}

/// What one stub player answers for a property: `None` never answers.
type Answers = fn(&str, &str) -> Option<Option<OwnedValue>>;

/// A bus with `names` whose players answer through `answers`; the programs
/// behind them all have process id 1.
struct Bus {
    client: Connection,
    asked: Arc<std::sync::Mutex<Vec<String>>>,
    _serving: tokio::task::JoinHandle<()>,
}

impl Bus {
    async fn new(names: &'static [&'static str], answers: Answers) -> Self {
        let (a, b) = std::os::unix::net::UnixStream::pair().unwrap();
        let server = zbus::connection::Builder::async_io_unix_stream(a)
            .server(zbus::Guid::generate())
            .unwrap()
            .p2p()
            .build();
        let client = zbus::connection::Builder::async_io_unix_stream(b)
            .p2p()
            .build();
        let (server, client) = tokio::join!(server, client);
        let (server, client) = (server.unwrap(), client.unwrap());
        let asked = Arc::new(std::sync::Mutex::new(Vec::new()));
        let log = Arc::clone(&asked);
        let mut calls = MessageStream::from(&server);
        let serving = tokio::spawn(async move {
            while let Some(Ok(call)) = calls.next().await {
                let header = call.header();
                if header.message_type() != Type::MethodCall {
                    continue;
                }
                let sent = match header.member().unwrap().as_str() {
                    "ListNames" => server.reply(&header, &names).await,
                    "GetConnectionUnixProcessID" => server.reply(&header, &1_u32).await,
                    _ => {
                        let to = header.destination().unwrap().to_string();
                        let body = call.body();
                        let (_, property): (&str, &str) = body.deserialize().unwrap();
                        log.lock().unwrap().push(format!("{to} {property}"));
                        match answers(&to, property) {
                            Some(Some(value)) => server.reply(&header, &*value).await,
                            Some(None) => {
                                let name = "org.freedesktop.DBus.Error.Failed";
                                server.reply_error(&header, name, &"no").await
                            }
                            None => continue,
                        }
                    }
                };
                sent.unwrap();
            }
        });
        Self {
            client,
            asked,
            _serving: serving,
        }
    }

    async fn songs(&self, skip: fn(&str) -> bool) -> Option<Vec<PlayingSong>> {
        read(&self.client, skip, 4_242).await
    }
}

fn plays(to: &str, property: &str) -> Option<Option<OwnedValue>> {
    Some(
        match property {
            "PlaybackStatus" if to.ends_with("paused") => Some(Value::from("Paused")),
            "PlaybackStatus" => Some("Playing".into()),
            "Metadata" => return Some(Some(song_of(to))),
            "Position" => Some(12_345_678_i64.into()),
            "Identity" if to == SPOTIFY => Some(" Spotify ".into()),
            _ => None,
        }
        .map(|value| value.try_into().unwrap()),
    )
}

#[tokio::test]
async fn the_playing_ones_are_read_by_name() {
    const NAMES: &[&str] = &[
        "org.mpris.MediaPlayer2.vlc.instance_1_123",
        "org.example.Other",
        "org.mpris.MediaPlayer2.paused",
        SPOTIFY,
        "org.mpris.MediaPlayer2.firefox.instance9",
        MIRROR,
    ];
    let bus = Bus::new(NAMES, plays).await;
    let songs = bus.songs(|id| id == "firefox").await.unwrap();
    let ids: Vec<_> = songs.iter().map(|song| song.player_id.as_str()).collect();
    assert_eq!(ids, ["spotify", "vlc"]);
    assert_eq!(songs[0].player_name.as_deref(), Some("Spotify"));
    assert_eq!(songs[1].player_name, None);
    assert_eq!(songs[0].title, SPOTIFY);
    assert_eq!(songs[0].artist, "Band, Guest");
    assert_eq!(songs[0].position_ms, 12_345);
    assert_eq!(songs[0].duration_ms, 215_500);
    let asked = bus.asked.lock().unwrap();
    assert!(!asked.iter().any(|ask| ask.contains("firefox")));
    assert!(
        !asked.iter().any(|ask| ask.contains("paused Metadata")),
        "a paused player tells no song"
    );
}

/// Edge case: one player hangs. It is left out, and the others are still read.
#[tokio::test]
async fn a_player_that_hangs_is_left_out() {
    fn answers(to: &str, property: &str) -> Option<Option<OwnedValue>> {
        if to.ends_with("hangs") {
            return None;
        }
        plays(to, property)
    }
    let bus = Bus::new(&["org.mpris.MediaPlayer2.hangs", SPOTIFY], answers).await;
    let songs = bus.songs(|_| false).await.unwrap();
    assert_eq!(songs.len(), 1);
    assert_eq!(songs[0].player_id, "spotify");
}

#[tokio::test]
async fn a_player_without_a_position_starts_at_the_beginning() {
    fn answers(to: &str, property: &str) -> Option<Option<OwnedValue>> {
        if property == "Position" {
            return Some(None);
        }
        plays(to, property)
    }
    let bus = Bus::new(&[SPOTIFY], answers).await;
    assert_eq!(bus.songs(|_| false).await.unwrap()[0].position_ms, 0);
}

#[tokio::test]
async fn the_sound_of_this_process_is_no_song() {
    let bus = Bus::new(&[SPOTIFY], plays).await;
    assert_eq!(read(&bus.client, |_| false, 1).await.unwrap(), []);
}

#[test]
fn an_id_stays_the_same_between_runs() {
    for (name, id) in [
        ("org.mpris.MediaPlayer2.spotify", "spotify"),
        ("org.mpris.MediaPlayer2.vlc.instance12345", "vlc"),
        (
            "org.mpris.MediaPlayer2.org.gnome.Lollypop",
            "org.gnome.Lollypop",
        ),
        ("org.mpris.MediaPlayer2.foo.instance", "foo"),
        ("org.mpris.MediaPlayer2..instance7", ".instance7"),
    ] {
        assert_eq!(player_id(name), id);
    }
}

#[test]
fn a_player_that_gets_the_types_wrong_is_still_read() {
    let read = |entries: &[(&str, Value<'_>)]| about(metadata(entries));
    let got = read(&[
        ("xesam:title", " Song ".into()),
        ("xesam:artist", "Solo".into()),
        ("mpris:length", 90_000_000_u64.into()),
    ]);
    assert_eq!(got.title, "Song");
    assert_eq!(got.artist, "Solo");
    assert_eq!(got.duration_ms, 90_000);
    let length = |value: Value<'_>| read(&[("mpris:length", value)]).duration_ms;
    assert_eq!(length(60_000_000_i32.into()), 60_000);
    assert_eq!(length((-1_i64).into()), 0);
    assert_eq!(length("long".into()), 0);
    let got = read(&[("xesam:artist", vec!["", " Band "].into())]);
    assert_eq!(got.artist, "Band");
    assert_eq!(about(metadata(&[])), About::default());
    assert_eq!(
        about(Value::from("no list").try_into().unwrap()),
        About::default()
    );
}

#[test]
fn the_parent_is_found_behind_a_name_with_brackets() {
    assert_eq!(parent("42 (my (odd) app) S 7 42 42 0"), Some(7));
    assert_eq!(parent("42 (cut"), None);
    assert_eq!(parent("42 (short) S"), None);
}
