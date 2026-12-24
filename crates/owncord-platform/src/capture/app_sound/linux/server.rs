//! One connection to the sound server, over the public protocol of the
//! `pulseaudio` crate: its own client cannot list streams. After
//! J3vb/OwnCord `Client/src-tauri/src/native_voice/share_audio.rs`
//! (AGPL-3.0).

use std::ffi::{CStr, CString, OsStr};
use std::io::{self, Cursor, Read as _, Write as _};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use pulseaudio::protocol::stream::{BufferAttr, StreamFlags};
use pulseaudio::protocol::{
    self, AuthParams, ChannelMap, ChannelVolume, Command, CommandReply, Prop, Props, ProtocolError,
    RecordStreamParams, SampleFormat, SampleSpec,
};

use super::super::{BLOCK, RATE};

/// A write that takes longer than this ends the connection: a server that
/// hangs must not keep a stop waiting.
const WRITE_WAIT: Duration = Duration::from_millis(250);
/// The channel of what is not sound.
pub(super) const CONTROL: u32 = u32::MAX;
const OUR_NAME: &CStr = c"OwnCord share sound";
/// Bytes in 10 ms.
#[expect(clippy::cast_possible_truncation, reason = "1920")]
pub(super) const PIECE: u32 = (BLOCK * 2) as u32;

/// Bytes of the cookie.
const COOKIE: usize = 256;

/// Why a request did not work.
#[derive(Debug, thiserror::Error)]
pub(super) enum Fail {
    /// The server said no; the connection is fine.
    #[error("refused: {0}")]
    Refused(String),
    /// The answer cannot be read; the next packet starts where it should.
    /// With the first number in it, which names what was made.
    #[error("not read: {0}")]
    Unread(ProtocolError, Option<u32>),
    /// The connection is not.
    #[error(transparent)]
    Io(#[from] io::Error),
}

fn into_io(error: ProtocolError) -> io::Error {
    match error {
        ProtocolError::Io(error) => error,
        other => io::Error::new(io::ErrorKind::InvalidData, other),
    }
}

/// A path in the server's own way to write addresses: `unix:/path` or
/// `/path`, with `{machine}` before it or not. Others are not on this PC.
fn local(entry: &str) -> Option<PathBuf> {
    let entry = match entry.strip_prefix('{') {
        Some(rest) => rest.split_once('}')?.1,
        None => entry,
    };
    let path = entry.strip_prefix("unix:").unwrap_or(entry);
    path.starts_with('/').then(|| PathBuf::from(path))
}

/// The server's socket, where PulseAudio's own library looks: at the
/// addresses in `PULSE_SERVER`, or else in the two folders. A server on
/// another machine is not used.
fn socket(
    server: Option<&str>,
    pulse: Option<&OsStr>,
    runtime: Option<&OsStr>,
    exists: impl Fn(&Path) -> bool,
) -> Option<PathBuf> {
    let server = server.map(str::trim).filter(|s| !s.is_empty());
    let named: Vec<_> = server
        .into_iter()
        .flat_map(str::split_whitespace)
        .filter_map(local)
        .collect();
    if server.is_some() && named.is_empty() {
        return None;
    }
    let pulse = pulse.map(|dir| Path::new(dir).join("native"));
    let runtime = runtime.map(|dir| Path::new(dir).join("pulse/native"));
    named
        .into_iter()
        .chain(pulse)
        .chain(runtime)
        .find(|path| exists(path))
}

pub(super) fn connect() -> io::Result<UnixStream> {
    let path = socket(
        std::env::var("PULSE_SERVER").ok().as_deref(),
        std::env::var_os("PULSE_RUNTIME_PATH").as_deref(),
        std::env::var_os("XDG_RUNTIME_DIR").as_deref(),
        Path::exists,
    );
    let path = path.ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no sound server"))?;
    UnixStream::connect(path)
}

/// One packet, as it came.
pub(super) struct Packet {
    pub(super) channel: u32,
    raw: Vec<u8>,
}

impl Packet {
    pub(super) fn payload(&self) -> &[u8] {
        self.raw
            .get(protocol::DESCRIPTOR_SIZE..)
            .unwrap_or_default()
    }

    /// The number and command of a packet that is not sound. One that cannot
    /// be read is left out: the next packet starts where it should.
    pub(super) fn command(&self, version: u16) -> Option<(u32, Command)> {
        if self.channel != CONTROL {
            return None;
        }
        Command::read_tag_prefixed(&mut Cursor::new(self.payload()), version).ok()
    }

    pub(super) fn reply<T: CommandReply>(&self, version: u16) -> Result<T, Fail> {
        protocol::read_reply_message::<T>(&mut Cursor::new(&self.raw[..]), version)
            .map(|(_, reply)| reply)
            .map_err(|error| match error {
                ProtocolError::ServerError(error) => Fail::Refused(error.to_string()),
                other => Fail::Unread(other, self.first()),
            })
    }

    /// The first number of an answer. The command and the number of the
    /// request come before it, each with a byte that says what follows.
    fn first(&self) -> Option<u32> {
        let number = self.payload().get(11..15)?;
        Some(u32::from_be_bytes(number.try_into().ok()?))
    }
}

/// The socket, packet by packet.
pub(super) struct Wire {
    pub(super) socket: UnixStream,
    read: Vec<u8>,
    pub(super) version: u16,
    number: u32,
}

impl Wire {
    pub(super) fn new(socket: UnixStream) -> io::Result<Self> {
        socket.set_write_timeout(Some(WRITE_WAIT))?;
        Ok(Self {
            socket,
            read: Vec::new(),
            version: protocol::MAX_VERSION,
            number: 0,
        })
    }

    /// Sends a command; its answer carries the number this gives.
    pub(super) fn send(&mut self, command: &Command) -> io::Result<u32> {
        self.number = self.number.wrapping_add(1);
        let mut message = Vec::new();
        protocol::write_command_message(&mut message, self.number, command, self.version)
            .map_err(into_io)?;
        self.socket.write_all(&message)?;
        Ok(self.number)
    }

    fn whole(&mut self) -> io::Result<Option<Packet>> {
        let Some(mut head) = self.read.get(..protocol::DESCRIPTOR_SIZE) else {
            return Ok(None);
        };
        let head = protocol::read_descriptor(&mut head).map_err(into_io)?;
        let length = head.length as usize;
        if length > protocol::MAX_MEMBLOCKQ_LENGTH {
            let error = "a packet that is too large";
            return Err(io::Error::new(io::ErrorKind::InvalidData, error));
        }
        let all = protocol::DESCRIPTOR_SIZE + length;
        Ok((self.read.len() >= all).then(|| Packet {
            channel: head.channel,
            raw: self.read.drain(..all).collect(),
        }))
    }

    /// The next packet, or `None` when none is there at `until`.
    pub(super) fn next(&mut self, until: Instant) -> io::Result<Option<Packet>> {
        let mut piece = [0u8; 16 * 1024];
        loop {
            if let Some(packet) = self.whole()? {
                return Ok(Some(packet));
            }
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(None);
            }
            // Zero would mean for ever.
            let left = left.max(Duration::from_millis(1));
            self.socket.set_read_timeout(Some(left))?;
            match self.socket.read(&mut piece) {
                Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
                Ok(n) => self.read.extend_from_slice(piece.get(..n).unwrap_or(&[])),
                Err(error)
                    if matches!(
                        error.kind(),
                        io::ErrorKind::WouldBlock
                            | io::ErrorKind::TimedOut
                            | io::ErrorKind::Interrupted
                    ) => {}
                Err(error) => return Err(error),
            }
        }
    }
}

/// The bytes that let this user in, from where PulseAudio's own library
/// looks: the file in `PULSE_COOKIE`, the one in the folder for settings, or
/// an older one. As there, a file of another length is passed over, and
/// without any the server gets zeros.
fn cookie(
    named: Option<&OsStr>,
    settings: Option<&OsStr>,
    home: Option<&OsStr>,
    read: impl Fn(&Path) -> Option<Vec<u8>>,
) -> Vec<u8> {
    let home = home.map(Path::new);
    let settings = settings
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
        .or_else(|| Some(home?.join(".config")))
        .map(|dir| dir.join("pulse"));
    // A name that is no whole path is one in that folder.
    let named = named.filter(|name| !name.is_empty()).and_then(|name| {
        let name = Path::new(name);
        settings
            .as_ref()
            .map(|dir| dir.join(name))
            .or_else(|| name.is_absolute().then(|| name.to_owned()))
    });
    named
        .into_iter()
        .chain(settings.as_ref().map(|dir| dir.join("cookie")))
        .chain(home.map(|dir| dir.join(".pulse-cookie")))
        .filter_map(|path| read(&path))
        .find(|bytes| bytes.len() == COOKIE)
        .unwrap_or_else(|| vec![0; COOKIE])
}

/// The first command: who we are.
pub(super) fn hello() -> Command {
    let cookie = cookie(
        std::env::var_os("PULSE_COOKIE").as_deref(),
        std::env::var_os("XDG_CONFIG_HOME").as_deref(),
        std::env::var_os("HOME").as_deref(),
        |path| std::fs::read(path).ok(),
    );
    Command::Auth(AuthParams {
        version: protocol::MAX_VERSION,
        supports_shm: false,
        supports_memfd: false,
        cookie,
    })
}

/// The second: our name.
pub(super) fn name() -> Command {
    let mut props = Props::new();
    props.set(Prop::ApplicationName, OUR_NAME);
    if let Ok(process) = CString::new(std::process::id().to_string()) {
        props.set(Prop::ApplicationProcessId, process);
    }
    Command::SetClientName(props)
}

/// The sound as this app takes it.
pub(super) const SOUND: SampleSpec = SampleSpec {
    format: SampleFormat::S16Le,
    channels: 2,
    sample_rate: RATE,
};

/// Asks a PipeWire session for this stream or none: a recording whose stream
/// just ended would get the default microphone.
const NO_FALLBACK: &CStr = c"node.dont-fallback";

/// Whether a recording got a microphone, by the name of what it is linked to.
/// What an output plays is a source called after the output, `x.monitor`. A
/// server that names nothing linked it to another program's stream.
pub(super) fn is_microphone(source: Option<&CStr>) -> bool {
    source.is_some_and(|name| !name.to_bytes().ends_with(b".monitor"))
}

/// Records what `stream` plays, before it is mixed with the others.
pub(super) fn record(stream: u32) -> Command {
    let mut props = Props::new();
    props.set(Prop::MediaName, OUR_NAME);
    props.set_bytes(NO_FALLBACK, c"true".to_bytes_with_nul());
    Command::CreateRecordStream(RecordStreamParams {
        sample_spec: SOUND,
        channel_map: ChannelMap::stereo(),
        buffer_attr: BufferAttr {
            fragment_size: PIECE,
            ..BufferAttr::default()
        },
        flags: StreamFlags {
            adjust_latency: true,
            no_move: true,
            ..StreamFlags::default()
        },
        direct_on_input_index: Some(stream),
        cvolume: Some(ChannelVolume::norm(2)),
        props,
        ..RecordStreamParams::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cookie_is_where_pulseaudio_s_own_library_looks() {
        let get = |named: Option<&str>,
                   settings: Option<&str>,
                   home: Option<&str>,
                   files: &[(&str, usize)]| {
            cookie(
                named.map(OsStr::new),
                settings.map(OsStr::new),
                home.map(OsStr::new),
                |path| {
                    let at = files.iter().position(|(p, _)| Path::new(p) == path)?;
                    Some(vec![u8::try_from(at).unwrap() + 1; files[at].1])
                },
            )
        };
        let files = [
            ("/named", 256),
            ("/set/pulse/cookie", 256),
            ("/home/a/.config/pulse/cookie", 256),
            ("/home/a/.pulse-cookie", 256),
            ("/set/pulse/other", 256),
        ];
        let home = Some("/home/a");
        for (named, settings, home, from, want) in [
            (Some("/named"), Some("/set"), home, 0, 1),
            (Some("other"), Some("/set"), home, 0, 5),
            (Some("/not/there"), Some("/set"), home, 0, 2),
            (None, Some("/set"), home, 0, 2),
            (Some(""), None, home, 0, 3),
            (None, Some("not/whole"), home, 0, 3),
            (None, None, home, 3, 4),
            (None, None, None, 0, 0),
            (None, None, home, 5, 0),
        ] {
            // The files before `from` are not there.
            let there: Vec<_> = (files.iter().enumerate())
                .map(|(i, &(path, long))| (if i < from { "" } else { path }, long))
                .collect();
            assert_eq!(get(named, settings, home, &there), [want; 256]);
        }
        // One that was cut off is passed over.
        let cut = [("/named", 100), ("/home/a/.pulse-cookie", 256)];
        assert_eq!(get(Some("/named"), None, home, &cut), [2; 256]);
    }

    #[test]
    fn a_recording_may_not_fall_back_to_the_microphone() {
        let Command::CreateRecordStream(params) = record(7) else {
            panic!("a recording");
        };
        assert_eq!(params.direct_on_input_index, Some(7));
        assert_eq!(
            params.props.get_bytes(NO_FALLBACK),
            Some(&b"true\0"[..]),
            "as the session reads it"
        );
        assert!(is_microphone(Some(c"alsa_input.usb-mic")));
        assert!(!is_microphone(Some(c"alsa_output.pci.monitor")));
        assert!(!is_microphone(None), "another program's stream");
    }

    #[test]
    fn the_socket_is_where_pulseaudio_s_own_library_looks() {
        let find = |server, pulse: Option<&str>, runtime: Option<&str>| {
            socket(
                server,
                pulse.map(OsStr::new),
                runtime.map(OsStr::new),
                |_| true,
            )
        };
        let path = |p: &str| Some(PathBuf::from(p));
        let dirs = (Some("/rt"), Some("/run/user/1"));
        for (server, want) in [
            (Some("unix:/run/p/native"), "/run/p/native"),
            (Some("/run/q/native"), "/run/q/native"),
            (Some("{abc}unix:/run/m/native tcp:host"), "/run/m/native"),
            (Some("{abc}/run/b/native"), "/run/b/native"),
            (Some("  "), "/rt/native"),
            (None, "/rt/native"),
        ] {
            assert_eq!(find(server, dirs.0, dirs.1), path(want), "{server:?}");
        }
        assert_eq!(find(None, None, dirs.1), path("/run/user/1/pulse/native"));
        // Only one on another machine.
        assert_eq!(find(Some("tcp:host"), dirs.0, dirs.1), None);
        assert_eq!(socket(None, None, Some(OsStr::new("/x")), |_| false), None);
        assert_eq!(find(None, None, None), None);
    }
}
