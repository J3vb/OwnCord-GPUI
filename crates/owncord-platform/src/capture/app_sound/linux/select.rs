//! Which streams at the sound server to record: never this app's own. After
//! J3vb/OwnCord `Client/src-tauri/src/native_voice/share_audio.rs`
//! (AGPL-3.0).

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::CStr;
use std::path::{Path, PathBuf};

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
/// The id of a sandboxed app (Flatpak), as PipeWire found it.
const SANDBOX: &CStr = c"pipewire.access.portal.app_id";
/// On both ends of something that passes sound on: a loopback, a filter,
/// several speakers as one (PipeWire `module-loopback` and the like).
const PASSED_ON: &CStr = c"node.link-group";

/// The output of a stream that has none.
const NO_OUTPUT: u32 = u32::MAX;

/// What the sound server has open.
#[derive(Debug, Default)]
pub(super) struct Listing {
    pub(super) streams: Vec<SinkInputInfo>,
    pub(super) clients: Vec<ClientInfo>,
}

/// The sandbox (Flatpak) that a window's process runs in. The processes in
/// there give the sound server numbers that mean nothing out here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Sandbox {
    /// The app's id.
    app: String,
    /// The file the process runs: PulseAudio itself knows no ids.
    program: Option<String>,
}

impl Sandbox {
    /// `None` when `process` runs in none.
    pub(super) fn of(process: u32) -> Option<Self> {
        let place = PathBuf::from(format!("/proc/{process}"));
        let about = place.join("root/.flatpak-info");
        // Reading anything else could wait for ever.
        if !std::fs::metadata(&about).ok()?.is_file() {
            return None;
        }
        let program = std::fs::read_link(place.join("exe")).ok();
        let program = program.as_deref().and_then(Path::file_name);
        Some(Self {
            app: app_in(&std::fs::read_to_string(about).ok()?)?,
            program: program.and_then(|p| p.to_str()).map(str::to_owned),
        })
    }
}

/// The app's id in what Flatpak says about a sandbox.
fn app_in(about: &str) -> Option<String> {
    let app = about.lines().skip_while(|l| l.trim() != "[Application]");
    let mut app = app.skip(1).take_while(|l| !l.starts_with('['));
    let name = app.find_map(|l| l.strip_prefix("name="))?.trim();
    (!name.is_empty()).then(|| name.to_owned())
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

    /// The streams of other apps, on every output. What passes another
    /// output on (a filter, several speakers as one) is left out: the apps on
    /// that one are recorded themselves, and the call may play there. With
    /// PulseAudio itself that is a stream without a client.
    fn others(
        &self,
        me: u32,
        parent: &impl Fn(u32) -> Option<u32>,
    ) -> impl Iterator<Item = &SinkInputInfo> {
        let own = self.tree(me, parent);
        self.streams.iter().filter(move |stream| {
            stream.client_index.is_some()
                && text(&stream.props, PASSED_ON).is_none()
                && !self.is_ours(stream, me, &own)
        })
    }

    /// Whether the stream comes from the app in `sandbox`.
    fn plays_in(&self, stream: &SinkInputInfo, sandbox: &Sandbox) -> bool {
        let client = self.client(stream);
        let pipewire = client.is_some_and(|c| c.props.get_bytes(PIPEWIRE_PROCESS).is_some());
        match self.says(stream, SANDBOX) {
            Some(app) => app == sandbox.app,
            // PipeWire would say so.
            None if pipewire => false,
            None => sandbox.program.is_some() && self.says(stream, PROGRAM) == sandbox.program,
        }
    }

    /// The numbers of the streams to record; `sandbox` is that of the
    /// window's process.
    pub(super) fn wanted(
        &self,
        target: &Target,
        sandbox: Option<&Sandbox>,
        me: u32,
        parent: impl Fn(u32) -> Option<u32>,
    ) -> BTreeSet<u32> {
        let tree = match target {
            Target::Window { process, .. } => self.tree(*process, &parent),
            Target::Everything | Target::App(_) => BTreeSet::new(),
        };
        self.others(me, &parent)
            .filter(|stream| !stream.muted)
            // Nothing to record, for one that is moved or waits for a device.
            .filter(|stream| stream.sink_index != NO_OUTPUT)
            .filter(|stream| match target {
                Target::Everything => true,
                // 0 is a window of which nobody knows whose it is.
                Target::Window { process, .. } => {
                    *process != 0
                        && (self.processes(stream).any(|p| tree.contains(&p))
                            || sandbox.is_some_and(|s| self.plays_in(stream, s)))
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
        Listing { streams, clients }
    }

    fn everything(listing: &Listing) -> Vec<u32> {
        let wanted = listing.wanted(&Target::Everything, None, ME, |_| None);
        wanted.into_iter().collect()
    }

    #[test]
    fn a_stream_without_an_output_is_left_out() {
        let listing = listing(
            vec![client(1, "firefox", &[]), client(2, "mpv", &[])],
            vec![stream(5, NO_OUTPUT, 1, &[]), stream(6, 1, 2, &[])],
        );
        assert_eq!(everything(&listing), [6]);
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
        let wanted = listing.wanted(&Target::Everything, None, ME, |p| parents.get(&p).copied());
        assert_eq!(wanted, BTreeSet::from([6, 8]));
        assert_eq!(
            parent_of(std::process::id()),
            Some(std::os::unix::process::parent_id())
        );
    }

    #[test]
    fn every_output_counts_and_muted_streams_do_not() {
        let mut muted = stream(11, 1, 1, &[]);
        muted.muted = true;
        // The second output is another device, or one of an effects program
        // that plays on to the first: that part has no client or a group.
        let mut effects = stream(13, 1, 1, &[(PASSED_ON, "effects")]);
        let listing = |effects| {
            listing(
                vec![client(1, "app", &[])],
                vec![
                    stream(10, 1, 1, &[]),
                    muted.clone(),
                    stream(12, 2, 1, &[]),
                    effects,
                ],
            )
        };
        assert_eq!(everything(&listing(effects.clone())), [10, 12]);
        effects.props = Props::new();
        effects.client_index = None;
        assert_eq!(everything(&listing(effects)), [10, 12]);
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
            listing.wanted(&target, None, ME, |p| (p == 501).then_some(500))
        };
        assert_eq!(of(500), BTreeSet::from([10, 11]));
        // One that plays nothing: silence, not everything.
        assert_eq!(of(700), BTreeSet::new());
    }

    #[test]
    fn a_sandboxed_window_gives_its_app() {
        // As PipeWire tells of two Flatpak apps and one without a sandbox:
        // the number is that inside the sandbox.
        let of_pipewire = |app| [(PIPEWIRE_PROCESS, "900"), (PROCESS, "2"), (SANDBOX, app)];
        let plain = [(PIPEWIRE_PROCESS, "900"), (PROGRAM, "player")];
        let pipewire = listing(
            vec![
                client(1, "player", &of_pipewire("org.example.Player")),
                client(2, "radio", &of_pipewire("org.example.Radio")),
                client(3, "player", &plain),
            ],
            vec![
                stream(10, 1, 1, &[]),
                stream(11, 1, 2, &[]),
                stream(12, 1, 3, &[]),
            ],
        );
        let window = Target::Window {
            window: 0,
            process: 5220,
        };
        let sandbox = Sandbox {
            app: "org.example.Player".into(),
            program: Some("player".into()),
        };
        let of = |listing: &Listing, sandbox| {
            let wanted = listing.wanted(&window, sandbox, ME, |_| None);
            wanted.into_iter().collect::<Vec<_>>()
        };
        assert_eq!(of(&pipewire, Some(&sandbox)), [10]);
        assert_eq!(of(&pipewire, None), [0; 0]);
        // PulseAudio itself knows only the program.
        let pulse = listing(
            vec![
                client(1, "a", &[(PROCESS, "2"), (PROGRAM, "player")]),
                client(2, "b", &[(PROCESS, "2"), (PROGRAM, "radio")]),
                client(3, "c", &[(PROCESS, "2")]),
            ],
            vec![
                stream(10, 1, 1, &[]),
                stream(11, 1, 2, &[]),
                stream(12, 1, 3, &[]),
            ],
        );
        assert_eq!(of(&pulse, Some(&sandbox)), [10]);
        let nameless = Sandbox {
            program: None,
            ..sandbox.clone()
        };
        assert_eq!(of(&pulse, Some(&nameless)), [0; 0]);
    }

    #[test]
    fn a_sandbox_is_known_by_what_flatpak_says() {
        let about = "[Instance]\nname=no\n\n[Application]\nruntime=x\nname=org.example.Player\n\n[Context]\nname=no\n";
        assert_eq!(app_in(about), Some("org.example.Player".into()));
        assert_eq!(app_in("[Application]\nruntime=x\n[A]\nname=no\n"), None);
        assert_eq!(app_in(""), None);
        assert_eq!(Sandbox::of(std::process::id()), None);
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
                // On another output.
                stream(15, 2, 1, &[(NAME, "Player"), (PROGRAM, "player")]),
                // Says nothing about itself.
                stream(16, 1, 99, &[]),
            ],
        );
        let apps = listing.apps(ME, |_| None);
        let rows: Vec<_> = apps.iter().map(|a| (a.name.as_str(), a.playing)).collect();
        assert_eq!(
            rows,
            [
                ("Zed Radio", true),
                ("mpv", false),
                ("Player", true),
                ("Spotify", true)
            ]
        );
        let of = |app: usize| {
            let app = Target::App(apps[app].id.clone());
            listing.wanted(&app, None, ME, |_| None)
        };
        assert_eq!(of(3), BTreeSet::from([10, 12]));
        assert_eq!(of(2), BTreeSet::from([15]));
        assert_eq!(of(0), BTreeSet::from([13]));
    }
}
