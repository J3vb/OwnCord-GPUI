//! The list of running programs the user picks one from to add by hand.
//!
//! After J3vb/OwnCord (AGPL-3.0)
//! `Client/src-tauri/src/game_activity.rs`.

use std::collections::HashMap;

use owncord_platform::programs::Program;

use super::path_key;
use super::process::{Proc, UNKNOWN_START, file_name, is_helper};

/// One program in the "Add a game" list.
#[derive(Clone, PartialEq, Eq)]
pub struct ListedProgram {
    /// The executable's file name without its extension.
    pub name: String,
    /// Where it is, as shown and as kept for a game added by hand.
    pub path: String,
}

impl std::fmt::Debug for ListedProgram {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ListedProgram").finish_non_exhaustive()
    }
}

/// The most programs listed.
pub(super) const MAX_PROGRAMS: usize = 300;

/// The running programs to pick a game from: one per path, helpers and (on
/// Windows) the system's own programs left out, sorted by name.
#[must_use]
pub fn list_programs(programs: &[Program]) -> Vec<ListedProgram> {
    let procs: Vec<Proc> = programs.iter().map(Proc::new).collect();
    list_procs(&procs, windows_dir().as_deref())
}

/// The Windows directory, normalised, where there is one.
pub(super) fn windows_dir() -> Option<String> {
    if !cfg!(windows) {
        return None;
    }
    let dir = std::env::var("SystemRoot")
        .or_else(|_| std::env::var("windir"))
        .ok()?;
    let dir = path_key(&dir);
    let dir = dir.trim_end_matches('/');
    (!dir.is_empty()).then(|| dir.to_string())
}

/// A file name without its last extension (`Game.exe` -> `Game`); a name that is
/// all extension (`.hidden`) is kept whole.
pub(super) fn file_stem(file: &str) -> &str {
    match file.rsplit_once('.') {
        Some((stem, _)) if !stem.is_empty() => stem,
        _ => file,
    }
}

/// Filter, de-duplicate by path, cap, then sort. When more than
/// [`MAX_PROGRAMS`] remain, the most recently started ones are kept (the
/// likeliest to be the game just launched); a start the OS would not give
/// counts as the oldest. Two instances of one program count as the newer one.
pub(super) fn list_procs(procs: &[Proc], windows_dir: Option<&str>) -> Vec<ListedProgram> {
    let mut index: HashMap<String, usize> = HashMap::new();
    let mut programs: Vec<(ListedProgram, u64)> = Vec::new();
    for proc in procs {
        let key = path_key(&proc.display);
        if key.is_empty() || is_helper(file_name(&key)) {
            continue;
        }
        let in_windows_dir = windows_dir.is_some_and(|dir| {
            key.strip_prefix(dir)
                .is_some_and(|rest| rest.starts_with('/'))
        });
        let name = file_stem(proc.display.rsplit(['/', '\\']).next().unwrap_or(""));
        if in_windows_dir || name.is_empty() {
            continue;
        }
        let started = if proc.started_at_ms == UNKNOWN_START {
            0
        } else {
            proc.started_at_ms
        };
        match index.get(&key).and_then(|at| programs.get_mut(*at)) {
            Some((_, newest)) => *newest = started.max(*newest),
            None => {
                index.insert(key, programs.len());
                programs.push((
                    ListedProgram {
                        name: name.to_string(),
                        path: proc.display.clone(),
                    },
                    started,
                ));
            }
        }
    }
    if programs.len() > MAX_PROGRAMS {
        programs.sort_by(|a, b| {
            b.1.cmp(&a.1)
                .then_with(|| (&a.0.name, &a.0.path).cmp(&(&b.0.name, &b.0.path)))
        });
        programs.truncate(MAX_PROGRAMS);
    }
    let mut programs: Vec<ListedProgram> = programs.into_iter().map(|(p, _)| p).collect();
    programs.sort_by(|a, b| {
        (a.name.to_lowercase(), &a.name, &a.path).cmp(&(b.name.to_lowercase(), &b.name, &b.path))
    });
    programs
}
