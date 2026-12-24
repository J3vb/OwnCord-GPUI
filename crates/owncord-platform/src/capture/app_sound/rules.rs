//! Which process plays an app's sound on Windows, and which processes are
//! this app's own. After J3vb/OwnCord
//! `Client/src-tauri/src/windows_app_audio/{mod,music}.rs` (AGPL-3.0).

use std::collections::{HashMap, HashSet};

use super::{BLOCK, Block, SoundProblem};

/// The first build of Windows with process loopback (Windows 10 2004).
#[cfg(windows)]
pub(super) const FIRST_BUILD: u32 = 19_041;

/// Longer chains of processes than this are not followed.
const MOST_PARENTS: usize = 64;

/// The process that started each process.
pub(super) type Parents = HashMap<u32, u32>;

/// This process and what it started, and the processes it comes from. The
/// sound of either would bring the call back to those in it. The desktop
/// shell counts as one it comes from: it started most of what runs, also
/// when an update or a restart started this app.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Family {
    pub(super) own: HashSet<u32>,
    pub(super) before: HashSet<u32>,
}

impl Family {
    /// `created` gives when a process was made.
    pub(super) fn of(
        me: u32,
        shell: Option<u32>,
        parents: &Parents,
        created: impl Fn(u32) -> Option<u64>,
    ) -> Self {
        let mut before = before(me, parents, &created);
        before.extend(shell);
        Self {
            own: started_by(me, parents, &created),
            before,
        }
    }

    fn has(&self, process: u32) -> bool {
        self.own.contains(&process) || self.before.contains(&process)
    }

    /// Whether `process` may be captured.
    pub(super) fn check(&self, process: u32, parents: &Parents) -> Result<u32, SoundProblem> {
        if process == 0 || !parents.contains_key(&process) {
            Err(SoundProblem::Gone)
        } else if self.has(process) {
            Err(SoundProblem::Failed)
        } else {
            Ok(process)
        }
    }
}

/// Whether `parent` really started `child`. Windows keeps the number of a
/// parent that ended and gives it to a new process later, which is then the
/// younger of the two. While either age is unknown the link counts: that at
/// worst refuses a capture, the other mistake lets the call hear itself.
fn started(child: u32, parent: u32, created: &impl Fn(u32) -> Option<u64>) -> bool {
    match (created(child), created(parent)) {
        (Some(child), Some(parent)) => parent <= child,
        _ => true,
    }
}

fn before(me: u32, parents: &Parents, created: &impl Fn(u32) -> Option<u64>) -> HashSet<u32> {
    let mut before = HashSet::new();
    let mut current = me;
    for _ in 0..MOST_PARENTS {
        match parents.get(&current) {
            Some(&parent)
                if parent != 0
                    && parent != me
                    && parent != current
                    && started(current, parent, created)
                    && before.insert(parent) =>
            {
                current = parent;
            }
            _ => break,
        }
    }
    before
}

fn started_by(me: u32, parents: &Parents, created: &impl Fn(u32) -> Option<u64>) -> HashSet<u32> {
    let mut children: HashMap<u32, Vec<u32>> = HashMap::new();
    for (&child, &parent) in parents {
        if child != parent {
            children.entry(parent).or_default().push(child);
        }
    }
    let mut tree = HashSet::from([me]);
    let mut open = vec![me];
    while let Some(parent) = open.pop() {
        for &child in children.get(&parent).into_iter().flatten() {
            if !tree.contains(&child) && started(child, parent, created) {
                tree.insert(child);
                open.push(child);
            }
        }
    }
    tree
}

/// The window class of a Store app's frame, which another process draws.
const STORE_FRAME: &str = "ApplicationFrameWindow";
/// The class of the Store app's own window, inside that frame.
const STORE_APP: &str = "Windows.UI.Core.CoreWindow";

/// The process that plays the sound of a window of `class` that belongs to
/// `owner`. A Store app plays from the process of the window inside its
/// frame (`inside`: class and owner of each); `None` when that is not there,
/// as for an app that Windows put to sleep.
pub(super) fn player(
    class: &str,
    owner: u32,
    inside: impl FnOnce() -> Vec<(String, u32)>,
) -> Option<u32> {
    if class != STORE_FRAME {
        return Some(owner);
    }
    inside()
        .into_iter()
        .find(|(class, process)| class == STORE_APP && *process != owner && *process != 0)
        .map(|(_, process)| process)
}

/// A process that has the sound output open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Session {
    pub(super) process: u32,
    pub(super) playing: bool,
}

/// One entry for each app, named by its topmost process that runs the same
/// file: browsers and many players play from a process they started. `file`
/// gives the file name of a process; one without is not followed upwards.
pub(super) fn grouped(
    sessions: &[Session],
    parents: &Parents,
    family: &Family,
    file: impl Fn(u32) -> Option<String>,
) -> Vec<Session> {
    let mut apps: Vec<Session> = Vec::new();
    for session in sessions {
        // Process 0 plays Windows' own sounds.
        if session.process == 0 || family.has(session.process) {
            continue;
        }
        let own_file = file(session.process);
        let mut top = session.process;
        for _ in 0..MOST_PARENTS {
            match parents.get(&top) {
                Some(&parent)
                    if parent != 0
                        && parent != top
                        && !family.has(parent)
                        && own_file.is_some()
                        && file(parent) == own_file =>
                {
                    top = parent;
                }
                _ => break,
            }
        }
        match apps.iter_mut().find(|app| app.process == top) {
            Some(app) => app.playing |= session.playing,
            None => apps.push(Session {
                process: top,
                playing: session.playing,
            }),
        }
    }
    apps
}

/// The `length` bytes from `start`, as far as they are in `whole`.
pub(super) fn part(whole: &[u8], start: usize, length: usize) -> &[u8] {
    let rest = whole.get(start..).unwrap_or_default();
    &rest[..length.min(rest.len())]
}

fn last(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or_default()
}

/// The file name in a path, in lower case.
pub(super) fn file_name(path: &str) -> Option<String> {
    let name = last(path);
    (!name.is_empty()).then(|| name.to_lowercase())
}

/// The file name without its ending.
pub(super) fn file_stem(path: &str) -> Option<String> {
    let name = last(path);
    let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
    (!stem.is_empty()).then(|| stem.to_owned())
}

/// Cuts packets of any size into blocks.
pub(super) struct Blocks {
    block: Block,
    filled: usize,
}

impl Default for Blocks {
    fn default() -> Self {
        Self {
            block: [0; BLOCK],
            filled: 0,
        }
    }
}

impl Blocks {
    /// Adds samples from -1 to 1, left and right in turn; `done` gets each
    /// full block.
    pub(super) fn push(
        &mut self,
        samples: impl IntoIterator<Item = f32>,
        mut done: impl FnMut(&Block),
    ) {
        for sample in samples {
            if let Some(place) = self.block.get_mut(self.filled) {
                *place = whole(sample);
            }
            self.filled += 1;
            if self.filled == BLOCK {
                self.filled = 0;
                done(&self.block);
            }
        }
    }
}

#[expect(clippy::cast_possible_truncation, reason = "inside the range of i16")]
fn whole(sample: f32) -> i16 {
    (sample * 32768.0).clamp(-32768.0, 32767.0) as i16
}

/// The pixels of an icon from its colours (blue, green, red, alpha) and its
/// mask, which old icons without alpha need.
pub(super) fn icon_pixels(mut colours: Vec<u8>, mask: Option<&[u8]>) -> Vec<u8> {
    let (pixels, _) = colours.as_chunks_mut::<4>();
    let old = pixels.iter().all(|p| p[3] == 0);
    for pixel in pixels.iter_mut() {
        pixel.swap(0, 2);
        if old {
            pixel[3] = 255;
        }
    }
    if let (true, Some(mask)) = (old, mask) {
        for (pixel, mask) in pixels.iter_mut().zip(mask.as_chunks::<4>().0) {
            // White hides.
            if mask[0] != 0 {
                pixel[3] = 0;
            }
        }
    }
    colours
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unknown(_: u32) -> Option<u64> {
        None
    }

    fn born(times: &[(u32, u64)]) -> impl Fn(u32) -> Option<u64> {
        let times: HashMap<_, _> = times.iter().copied().collect();
        move |process| times.get(&process).copied()
    }

    #[test]
    fn the_family_is_what_this_process_started_and_comes_from() {
        // 1 > 2 > 7 (this one) > 8 > 9; 20 is a stranger.
        let parents = Parents::from([(2, 1), (7, 2), (8, 7), (9, 8), (20, 1), (1, 0)]);
        let family = Family::of(7, None, &parents, unknown);
        assert_eq!(family.own, HashSet::from([7, 8, 9]));
        assert_eq!(family.before, HashSet::from([1, 2]));
        for process in [1, 2, 7, 8, 9] {
            assert_eq!(family.check(process, &parents), Err(SoundProblem::Failed));
        }
        assert_eq!(family.check(20, &parents), Ok(20));
        for gone in [0, 99] {
            assert_eq!(family.check(gone, &parents), Err(SoundProblem::Gone));
        }
    }

    #[test]
    fn a_number_that_was_used_again_is_no_parent() {
        // 3 is younger than 7, which names it as its parent.
        let parents = Parents::from([(7, 3), (3, 1), (5, 7)]);
        let family = Family::of(7, None, &parents, born(&[(7, 10), (3, 20), (5, 5), (1, 1)]));
        assert_eq!(family.before, HashSet::new());
        // 5 is older than 7, so 7 did not start it.
        assert_eq!(family.own, HashSet::from([7]));
        // With one age unknown both count.
        let family = Family::of(7, None, &parents, born(&[(7, 10)]));
        assert_eq!(family.before, HashSet::from([3, 1]));
        assert_eq!(family.own, HashSet::from([7, 5]));
    }

    /// Edge case: an installer started this app and ended, so nothing leads
    /// back to the shell (1), which also started a music player (20).
    #[test]
    fn the_shell_is_refused_whoever_started_this_app() {
        let parents = Parents::from([(7, 3), (1, 0), (20, 1), (21, 20)]);
        let family = Family::of(7, Some(1), &parents, unknown);
        assert_eq!(family.check(1, &parents), Err(SoundProblem::Failed));
        assert_eq!(family.check(20, &parents), Ok(20));
        assert_eq!(family.own, HashSet::from([7]));
        // A desktop without a shell refuses nothing more.
        let family = Family::of(7, None, &parents, unknown);
        assert_eq!(family.check(1, &parents), Ok(1));
    }

    #[test]
    fn a_circle_of_parents_ends() {
        let parents = Parents::from([(7, 3), (3, 4), (4, 3), (9, 9), (8, 7), (7, 8)]);
        let family = Family::of(7, None, &parents, unknown);
        assert_eq!(family.own, HashSet::from([7, 8]));
        assert!(family.before.len() <= 2);
    }

    #[test]
    fn a_store_app_plays_from_the_window_inside_its_frame() {
        let bar = || ("ApplicationFrameTitleBarWindow".to_owned(), 100);
        let app = |process| (STORE_APP.to_owned(), process);
        assert_eq!(
            player(STORE_FRAME, 100, || vec![bar(), app(300)]),
            Some(300)
        );
        assert_eq!(player(STORE_FRAME, 100, || vec![bar(), app(100)]), None);
        assert_eq!(player(STORE_FRAME, 100, Vec::new), None);
        assert_eq!(
            player("Chrome_WidgetWin_1", 200, || panic!("not asked")),
            Some(200)
        );
    }

    #[test]
    fn an_app_is_its_topmost_process_with_the_same_file() {
        // explorer(1) > spotify(10) > 11 > 12; chrome(20) > 21; game(31) from
        // a launcher(30); 40 cannot be named; 6 is this app, 5 started it.
        let parents = Parents::from([
            (1, 0),
            (10, 1),
            (11, 10),
            (12, 11),
            (20, 1),
            (21, 20),
            (30, 1),
            (31, 30),
            (40, 10),
            (5, 1),
            (6, 5),
            (50, 5),
        ]);
        let files = HashMap::from([
            (1, "explorer.exe"),
            (5, "x.exe"),
            (6, "owncord.exe"),
            (10, "spotify.exe"),
            (11, "spotify.exe"),
            (12, "spotify.exe"),
            (20, "chrome.exe"),
            (21, "chrome.exe"),
            (30, "launcher.exe"),
            (31, "game.exe"),
            (50, "x.exe"),
        ]);
        let family = Family {
            own: HashSet::from([6]),
            before: HashSet::from([5]),
        };
        let session = |process, playing| Session { process, playing };
        let apps = grouped(
            &[
                session(0, true),
                session(12, false),
                session(11, true),
                session(21, false),
                session(31, true),
                session(40, false),
                session(6, true),
                session(5, true),
                // Runs the same file as 5, which this app comes from.
                session(50, false),
            ],
            &parents,
            &family,
            |process| files.get(&process).map(|f| (*f).to_owned()),
        );
        assert_eq!(
            apps,
            [
                session(10, true),
                session(20, false),
                session(31, true),
                session(40, false),
                session(50, false),
            ]
        );
    }

    #[test]
    fn an_app_on_two_outputs_is_one_that_plays_when_either_does() {
        // 10 plays on one output and is quiet on another; 11, which it
        // started, is quiet on both.
        let parents = Parents::from([(10, 1), (11, 10), (20, 1)]);
        let session = |process, playing| Session { process, playing };
        let (default, headset) = (
            [session(10, false), session(11, false), session(20, false)],
            [session(11, false), session(10, true)],
        );
        let file = |process| match process {
            10 | 11 => Some("player.exe".to_owned()),
            20 => Some("browser.exe".to_owned()),
            _ => None,
        };
        for outputs in [[&default[..], &headset], [&headset, &default]] {
            let apps = grouped(&outputs.concat(), &parents, &Family::default(), file);
            assert_eq!(apps, [session(10, true), session(20, false)]);
        }
    }

    #[test]
    fn a_part_ends_where_the_whole_does() {
        assert_eq!(part(b"version", 3, 2), b"si");
        assert_eq!(part(b"version", 3, 100), b"sion");
        assert_eq!(part(b"version", 7, 1), b"");
        assert_eq!(part(b"version", 100, usize::MAX), b"");
    }

    #[test]
    fn file_names_come_from_both_kinds_of_path() {
        let path = r"C:\Program Files\foobar2000\Foobar2000.EXE";
        assert_eq!(file_name(path).as_deref(), Some("foobar2000.exe"));
        assert_eq!(file_stem(path).as_deref(), Some("Foobar2000"));
        assert_eq!(file_stem("noending").as_deref(), Some("noending"));
        assert_eq!(file_name(r"C:\folder\"), None);
    }

    #[test]
    fn packets_of_any_size_become_whole_blocks() {
        let mut blocks = Blocks::default();
        let mut done = Vec::new();
        // 441 samples a channel, three times: two blocks and 726 left over.
        for _ in 0..3 {
            blocks.push([0.5; 882], |b| done.push(*b));
        }
        assert_eq!(done.len(), 2);
        assert!(done.iter().flatten().all(|s| *s == 16_384));
        blocks.push([0.0; 234], |b| done.push(*b));
        assert_eq!(done.len(), 3);
        assert_eq!((done[2][725], done[2][726]), (16_384, 0));
        // Too loud stays inside the range.
        blocks.push([2.0, -2.0].repeat(480), |b| done.push(*b));
        assert_eq!(done[3][..2], [i16::MAX, i16::MIN]);
    }

    #[test]
    fn an_old_icon_gets_its_see_through_parts_from_the_mask() {
        let colours = vec![1, 2, 3, 0, 4, 5, 6, 0];
        let mask = [255, 255, 255, 0, 0, 0, 0, 0];
        assert_eq!(
            icon_pixels(colours.clone(), Some(&mask)),
            [3, 2, 1, 0, 6, 5, 4, 255]
        );
        assert_eq!(icon_pixels(colours, None), [3, 2, 1, 255, 6, 5, 4, 255]);
        // One with alpha keeps it, whatever the mask says.
        let colours = vec![1, 2, 3, 128, 4, 5, 6, 0];
        assert_eq!(
            icon_pixels(colours, Some(&mask)),
            [3, 2, 1, 128, 6, 5, 4, 0]
        );
    }
}
