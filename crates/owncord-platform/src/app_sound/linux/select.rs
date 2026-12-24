//! Which streams at the sound server to record: never this app's own. After
//! J3vb/OwnCord `Client/src-tauri/src/native_voice/share_audio.rs`
//! (AGPL-3.0).

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::CStr;

use pulseaudio::protocol::{ClientInfo, Props, SinkInputInfo};

use super::super::{App, AppId, Target};

/// The name cpal gives the connection the call plays through, before the
/// number of this process (cpal 0.18.2 `src/host/pulseaudio/mod.rs`,
/// `Host::new`). With PipeWire that connection carries the number of
/// PipeWire's own process, so only the name tells that it is ours.
const OURS: &str = "cpal-pulseaudio-";
/// The process of a client that speaks PipeWire itself; for others it is
/// PipeWire's own.
const PIPEWIRE_PROCESS: &CStr = c"pipewire.sec.pid";
const PROCESS: &CStr = c"application.process.id";
const PROGRAM: &CStr = c"application.process.binary";
const NAME: &CStr = c"application.name";
/// On both ends of something that passes sound on: a loopback, a filter,
/// several speakers as one (PipeWire `module-loopback` and the like).
const PASSED_ON: &CStr = c"node.link-group";

/// What the sound server has open.
#[derive(Debug, Default)]
pub(super) struct Listing {
    /// The output that is used by default.
    pub(super) output: Option<u32>,
    pub(super) streams: Vec<SinkInputInfo>,
    pub(super) clients: Vec<ClientInfo>,
}

fn text(props: &Props, key: &CStr) -> Option<String> {
    let bytes = props.get_bytes(key)?;
    let text = std::str::from_utf8(bytes).ok()?;
    let text = text.trim_end_matches('\0').trim();
    (!text.is_empty()).then(|| text.to_owned())
}

fn number(props: &Props, key: &CStr) -> Option<u32> {
    text(props, key)?.parse().ok()
}

impl Listing {
    fn client(&self, stream: &SinkInputInfo) -> Option<&ClientInfo> {
        let index = stream.client_index?;
        self.clients.iter().find(|c| c.index == index)
    }

    /// Something the stream says, or else its client.
    fn says(&self, stream: &SinkInputInfo, key: &CStr) -> Option<String> {
        text(&stream.props, key).or_else(|| text(&self.client(stream)?.props, key))
    }

    /// The processes the stream may belong to.
    fn processes(&self, stream: &SinkInputInfo) -> impl Iterator<Item = u32> {
        let client = self.client(stream);
        [
            number(&stream.props, PROCESS),
            client.and_then(|c| number(&c.props, PROCESS)),
            client.and_then(|c| number(&c.props, PIPEWIRE_PROCESS)),
        ]
        .into_iter()
        .flatten()
    }

    /// `process` and everything it started that has a stream.
    fn tree(&self, process: u32, parent: &impl Fn(u32) -> Option<u32>) -> BTreeSet<u32> {
        let named = self.streams.iter().flat_map(|s| self.processes(s));
        named
            .filter(|p| comes_from(*p, process, parent))
            .chain([process])
            .collect()
    }

    fn is_ours(&self, stream: &SinkInputInfo, me: u32, own: &BTreeSet<u32>) -> bool {
        let by_name = self.client(stream).is_some_and(|client| {
            let name = client.name.to_string_lossy();
            let rest = name.strip_prefix(OURS).unwrap_or_default();
            // Not 12 in 123.
            let digits = rest.split(|c: char| !c.is_ascii_digit()).next();
            digits.and_then(|d| d.parse().ok()) == Some(me)
        });
        by_name || self.processes(stream).any(|p| own.contains(&p))
    }

    /// The streams of other apps on the default output. An output that a
    /// filter makes (echo cancelling, several speakers as one) ends there
    /// too, with everything in it, so the others are left out; and so is
    /// what passes such an output on, as the call may play there. With
    /// PulseAudio itself that is a stream without a client.
    fn others(
        &self,
        me: u32,
        parent: &impl Fn(u32) -> Option<u32>,
    ) -> impl Iterator<Item = &SinkInputInfo> {
        let own = self.tree(me, parent);
        self.streams.iter().filter(move |stream| {
            Some(stream.sink_index) == self.output
                && stream.client_index.is_some()
                && text(&stream.props, PASSED_ON).is_none()
                && !self.is_ours(stream, me, &own)
        })
    }

    /// The numbers of the streams to record.
    pub(super) fn wanted(
        &self,
        target: &Target,
        me: u32,
        parent: impl Fn(u32) -> Option<u32>,
    ) -> BTreeSet<u32> {
        let tree = match target {
            Target::Window { process, .. } => self.tree(*process, &parent),
            Target::Everything | Target::App(_) => BTreeSet::new(),
        };
        self.others(me, &parent)
            .filter(|stream| !stream.muted)
            .filter(|stream| match target {
                Target::Everything => true,
                // 0 is a window of which nobody knows whose it is.
                Target::Window { process, .. } => {
                    *process != 0 && self.processes(stream).any(|p| tree.contains(&p))
                }
                Target::App(app) => self.app(stream).as_ref() == Some(app),
            })
            .map(|stream| stream.index)
            .collect()
    }

    /// The app of a stream: its program, or else its name. Not its process,
    /// which for a sandboxed app is a number from another system.
    fn app(&self, stream: &SinkInputInfo) -> Option<AppId> {
        let program = match self.says(stream, PROGRAM) {
            Some(program) => format!("program {program}"),
            None => format!("name {}", self.says(stream, NAME)?),
        };
        Some(AppId {
            process: 0,
            program,
        })
    }

    /// The apps with a stream.
    pub(super) fn apps(&self, me: u32, parent: impl Fn(u32) -> Option<u32>) -> Vec<App> {
        let mut apps: BTreeMap<String, App> = BTreeMap::new();
        for stream in self.others(me, &parent) {
            let Some(id) = self.app(stream) else {
                continue;
            };
            let name = self
                .says(stream, NAME)
                .or_else(|| self.says(stream, PROGRAM));
            let app = apps.entry(id.program.clone()).or_insert_with(|| App {
                id,
                name: name.unwrap_or_default(),
                icon: None,
                playing: false,
            });
            app.playing |= !stream.corked && !stream.muted;
        }
        apps.into_values().collect()
    }
}

fn comes_from(process: u32, from: u32, parent: &impl Fn(u32) -> Option<u32>) -> bool {
    let mut current = process;
    for _ in 0..64 {
        if current == from {
            return true;
        }
        match parent(current) {
            Some(next) if next > 1 => current = next,
            _ => return false,
        }
    }
    false
}

/// The process that started `process`, from `/proc`.
pub(super) fn parent_of(process: u32) -> Option<u32> {
    let stat = std::fs::read_to_string(format!("/proc/{process}/stat")).ok()?;
    // The name before it may hold spaces and brackets.
    let (_, rest) = stat.rsplit_once(')')?;
    rest.split_whitespace().nth(1)?.parse().ok()
}

#[cfg(test)]
pub(super) mod tests {
    use std::ffi::CString;

    use super::*;

    const ME: u32 = 1234;

    fn props(pairs: &[(&CStr, &str)]) -> Props {
        let mut props = Props::new();
        for (key, value) in pairs {
            let value = CString::new(*value).unwrap();
            props.set_bytes(*key, value.as_bytes_with_nul());
        }
        props
    }

    pub(crate) fn client(index: u32, name: &str, pairs: &[(&CStr, &str)]) -> ClientInfo {
        ClientInfo {
            index,
            name: CString::new(name).unwrap(),
            props: props(pairs),
            ..ClientInfo::default()
        }
    }

    pub(crate) fn stream(
        index: u32,
        output: u32,
        client: u32,
        pairs: &[(&CStr, &str)],
    ) -> SinkInputInfo {
        SinkInputInfo {
            index,
            sink_index: output,
            client_index: Some(client),
            props: props(pairs),
            ..SinkInputInfo::default()
        }
    }

    fn listing(clients: Vec<ClientInfo>, streams: Vec<SinkInputInfo>) -> Listing {
        Listing {
            output: Some(1),
            streams,
            clients,
        }
    }

    fn everything(listing: &Listing) -> Vec<u32> {
        let wanted = listing.wanted(&Target::Everything, ME, |_| None);
        wanted.into_iter().collect()
    }

    #[test]
    fn the_call_itself_is_known_by_the_name_of_its_connection() {
        let listing = listing(
            vec![
                client(1, "cpal-pulseaudio-1234", &[(PIPEWIRE_PROCESS, "900")]),
                client(2, "cpal-pulseaudio-12345", &[]),
                client(3, "cpal-pulseaudio-123", &[]),
            ],
            vec![
                stream(5, 1, 1, &[]),
                stream(6, 1, 2, &[]),
                stream(7, 1, 3, &[]),
            ],
        );
        assert_eq!(everything(&listing), [6, 7]);
    }

    #[test]
    fn streams_of_this_process_and_what_it_started_are_left_out() {
        let listing = listing(
            vec![
                client(1, "web", &[(PIPEWIRE_PROCESS, "900")]),
                client(2, "own", &[(PIPEWIRE_PROCESS, "1234")]),
                client(3, "other", &[(PIPEWIRE_PROCESS, "55")]),
            ],
            vec![
                stream(5, 1, 1, &[(PROCESS, "30")]),
                stream(6, 1, 1, &[(PROCESS, "777")]),
                stream(7, 1, 2, &[]),
                stream(8, 1, 3, &[]),
            ],
        );
        // 30 comes from 20, which this process started.
        let parents = BTreeMap::from([(30, 20), (20, ME), (777, 1)]);
        let wanted = listing.wanted(&Target::Everything, ME, |p| parents.get(&p).copied());
        assert_eq!(wanted, BTreeSet::from([6, 8]));
        assert_eq!(
            parent_of(std::process::id()),
            Some(std::os::unix::process::parent_id())
        );
    }

    #[test]
    fn muted_streams_and_other_outputs_are_left_out() {
        let mut muted = stream(11, 1, 1, &[]);
        muted.muted = true;
        let mut listing = listing(
            vec![client(1, "app", &[])],
            vec![stream(10, 1, 1, &[]), muted, stream(12, 2, 1, &[])],
        );
        assert_eq!(everything(&listing), [10]);
        listing.output = None;
        assert!(everything(&listing).is_empty());
    }

    /// Edge case: the call plays on an output that is passed on to the
    /// default one.
    #[test]
    fn what_passes_another_output_on_is_left_out() {
        let mut loopback = stream(11, 1, 1, &[(NAME, "Loopback")]);
        loopback.client_index = None;
        let listing = listing(
            vec![
                client(1, "player", &[]),
                client(2, "cpal-pulseaudio-1234", &[]),
                client(3, "pw-loopback", &[]),
            ],
            vec![
                stream(9, 2, 2, &[]),
                stream(10, 1, 1, &[]),
                loopback,
                stream(12, 1, 3, &[(PASSED_ON, "loopback-88-12")]),
            ],
        );
        assert_eq!(everything(&listing), [10]);
    }

    #[test]
    fn a_window_gives_its_app_and_what_that_started() {
        let listing = listing(
            vec![
                client(1, "firefox", &[(PROCESS, "500")]),
                client(2, "mpv", &[(PROCESS, "600")]),
            ],
            vec![
                stream(10, 1, 1, &[]),
                stream(11, 1, 2, &[(PROCESS, "501")]),
                stream(12, 1, 2, &[]),
            ],
        );
        let of = |process| {
            let target = Target::Window { window: 0, process };
            listing.wanted(&target, ME, |p| (p == 501).then_some(500))
        };
        assert_eq!(of(500), BTreeSet::from([10, 11]));
        // One that plays nothing: silence, not everything.
        assert_eq!(of(700), BTreeSet::new());
    }

    #[test]
    fn apps_are_told_apart_by_program_then_name() {
        let mut paused = stream(11, 1, 2, &[(NAME, "mpv")]);
        paused.corked = true;
        let listing = listing(
            vec![
                client(1, "Spotify", &[(NAME, "Spotify"), (PROCESS, "4")]),
                client(2, "mpv", &[]),
                client(3, "x", &[(NAME, "Zed Radio")]),
                client(4, "cpal-pulseaudio-1234", &[]),
            ],
            vec![
                stream(10, 1, 1, &[(PROGRAM, "spotify")]),
                stream(12, 1, 1, &[(PROGRAM, "spotify")]),
                paused,
                stream(13, 1, 3, &[]),
                stream(14, 1, 4, &[(PROGRAM, "owncord")]),
                stream(15, 2, 1, &[(PROGRAM, "elsewhere")]),
                // Says nothing about itself.
                stream(16, 1, 99, &[]),
            ],
        );
        let apps = listing.apps(ME, |_| None);
        let rows: Vec<_> = apps.iter().map(|a| (a.name.as_str(), a.playing)).collect();
        assert_eq!(
            rows,
            [("Zed Radio", true), ("mpv", false), ("Spotify", true)]
        );
        let of = |app: usize| listing.wanted(&Target::App(apps[app].id.clone()), ME, |_| None);
        assert_eq!(of(2), BTreeSet::from([10, 12]));
        assert_eq!(of(0), BTreeSet::from([13]));
    }
}
