//! The scan: the libraries read so far and which running program is the game.
//!
//! After J3vb/OwnCord (AGPL-3.0)
//! `Client/src-tauri/src/game_activity.rs`.

use std::collections::HashSet;

use super::libraries::{GameDir, Libraries};
use super::own_list::{ListEntry, list_matches, path_tails};
use super::process::{Proc, UNKNOWN_START, file_name, is_helper, unix_now_ms};
use super::{Choices, GameSource, RunningGame};

/// The libraries read so far, and the unfamiliar `steamapps/common/` folders
/// that already caused one re-read (so a tool folder with no manifest costs
/// one re-read, not one per scan).
pub(super) struct State {
    pub(super) libs: Libraries,
    pub(super) seen_unknown: HashSet<String>,
    /// The game reported by the last scan and the start time reported with it.
    /// While the same game keeps running the same start time is reused, so a
    /// process whose real start time the OS refused (reported as "now") does
    /// not move the answer on every poll.
    pub(super) current: Option<(String, u64)>,
}

/// What one pass over the process list found.
pub(super) struct Pick {
    pub(super) game: Option<RunningGame>,
    /// Folders under a library's `steamapps/common/` that no manifest explains.
    pub(super) unknown_dirs: Vec<String>,
}

fn earliest(candidates: Vec<RunningGame>) -> Option<RunningGame> {
    candidates
        .into_iter()
        .min_by(|a, b| (a.started_at_ms, &a.name).cmp(&(b.started_at_ms, &b.name)))
}

pub(super) fn pick(
    procs: &[Proc],
    libs: &Libraries,
    list: &[ListEntry],
    choices: &Choices,
    os: &str,
) -> Pick {
    let mut manual_hits = Vec::new();
    let mut library_hits = Vec::new();
    let mut list_hits = Vec::new();
    let mut unknown_dirs = Vec::new();
    for proc in procs {
        // The user's own entry claims the process before any automatic match.
        if let Some(name) = choices.manual_name(proc) {
            if !choices.is_hidden(name) {
                manual_hits.push(RunningGame {
                    name: name.to_string(),
                    source: GameSource::Manual,
                    started_at_ms: proc.started_at_ms,
                });
            }
            continue;
        }
        let mut in_library = false;
        for path in &proc.paths {
            if let Some(dir) = libs.game_dir_of(path) {
                // A helper is skipped without claiming the process, so a
                // genuine game (or list match) is still found among the rest.
                if !is_helper(file_name(path)) {
                    in_library = true;
                    if !choices.is_hidden(&dir.name) {
                        library_hits.push(detected(dir, proc));
                    }
                }
            } else if let Some(unknown) = libs.unknown_dir_of(path) {
                unknown_dirs.push(unknown);
            }
        }
        if in_library {
            continue;
        }
        let tails: HashSet<String> = proc.paths.iter().flat_map(|p| path_tails(p)).collect();
        if let Some(entry) = list
            .iter()
            .find(|e| list_matches(e, &tails, &proc.cmdline, os))
            .filter(|e| !choices.is_hidden(&e.name))
        {
            list_hits.push(RunningGame {
                name: entry.name.clone(),
                source: GameSource::List,
                started_at_ms: proc.started_at_ms,
            });
        }
    }
    unknown_dirs.sort();
    unknown_dirs.dedup();
    Pick {
        game: earliest(manual_hits)
            .or_else(|| earliest(library_hits))
            .or_else(|| earliest(list_hits)),
        unknown_dirs,
    }
}

fn detected(dir: &GameDir, proc: &Proc) -> RunningGame {
    RunningGame {
        name: dir.name.clone(),
        source: dir.source,
        started_at_ms: proc.started_at_ms,
    }
}

/// One scan: load the libraries on first use, match, and when the processes
/// include a library folder not seen before, re-read the libraries once and
/// match again.
pub(super) fn find_with(
    procs: &[Proc],
    state: &mut Option<State>,
    load: impl Fn() -> Libraries,
    list: &[ListEntry],
    choices: &Choices,
    os: &str,
) -> Option<RunningGame> {
    let st = state.get_or_insert_with(|| State {
        libs: load(),
        seen_unknown: HashSet::new(),
        current: None,
    });
    let first = pick(procs, &st.libs, list, choices, os);
    let mut fresh = false;
    for dir in &first.unknown_dirs {
        fresh |= st.seen_unknown.insert(dir.clone());
    }
    let mut game = if fresh {
        st.libs = load();
        pick(procs, &st.libs, list, choices, os).game
    } else {
        first.game
    };
    if let Some(game) = &mut game {
        // Only an unknown start borrows the one already shown, so a quick
        // restart of the same game still gets its own time.
        if game.started_at_ms == UNKNOWN_START {
            game.started_at_ms = match &st.current {
                Some((name, started)) if *name == game.name => *started,
                _ => unix_now_ms(),
            };
        }
        st.current = Some((game.name.clone(), game.started_at_ms));
    } else {
        st.current = None;
    }
    game
}
