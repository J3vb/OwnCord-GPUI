//! `check-limits`: how long a file and a function may be (D-550).
//!
//! The numbers are OwnCord's: 500 lines for a production file, 1,500 for a
//! test file, 100 lines and 20 branches for a function, four levels deep.
//! What was over them when a limit came in is listed in `xtask/limits.toml`
//! with a ceiling of its own, and that list only shrinks: a ceiling never
//! rises, and a new row has to be paid for by what the same change took off
//! the list. `cargo xtask update-lists` rewrites it under that rule.

mod list;
mod measure;

use anyhow::{Context, Result};

use crate::source;
use crate::workspace::Workspace;
use list::{Key, List};

/// Lines of a production file, without its `#[cfg(test)] mod` blocks.
const FILE_LINES: usize = 500;
/// Lines of a test file.
const TEST_FILE_LINES: usize = 1500;
/// Lines of code in a production function, without blank lines and comments.
const FN_LINES: usize = 100;
/// Ways through a production function: every `if`, loop, `&&`, `||`, guard,
/// `let else` and match arm longer than a line.
const FN_BRANCHES: usize = 20;
/// How deep blocks and closures nest in a production function.
const FN_DEPTH: usize = 4;

const LIST: &str = "xtask/limits.toml";

/// What a number is about. A file has one, a function three.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    File,
    TestFile,
    Lines,
    Branches,
    Depth,
}

impl Kind {
    fn limit(self) -> usize {
        match self {
            Kind::File => FILE_LINES,
            Kind::TestFile => TEST_FILE_LINES,
            Kind::Lines => FN_LINES,
            Kind::Branches => FN_BRANCHES,
            Kind::Depth => FN_DEPTH,
        }
    }

    /// Ceilings are rounded up to a multiple of this, so a small fix in a
    /// long file does not need the list.
    fn step(self) -> usize {
        match self {
            Kind::File | Kind::TestFile => 50,
            Kind::Lines => 10,
            Kind::Branches => 5,
            Kind::Depth => 1,
        }
    }

    fn ceiling(self, size: usize) -> usize {
        size.div_ceil(self.step()) * self.step()
    }
}

/// One measured file or function that is over its limit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Over {
    pub key: Key,
    pub size: usize,
}

/// Everything over a limit in the workspace, sorted.
fn measure_all(ws: &Workspace) -> Result<Vec<Over>> {
    let files = source::all_sources(ws)?;
    let test_only = measure::test_only(&files);
    let mut over = Vec::new();
    for file in &files {
        let test = test_only.contains(&file.rel);
        let mut add = |kind: Kind, name: &str, size| {
            if size > kind.limit() {
                let key = Key::new(kind, &file.rel, name);
                over.push(Over { key, size });
            }
        };
        let lines = measure::file_lines(file, test);
        add(if test { Kind::TestFile } else { Kind::File }, "", lines);
        if test {
            continue;
        }
        for (name, function) in measure::functions(file)? {
            add(Kind::Lines, &name, function.lines);
            add(Kind::Branches, &name, function.branches);
            add(Kind::Depth, &name, function.depth);
        }
    }
    over.sort_by(|a, b| a.key.cmp(&b.key));
    Ok(over)
}

fn read_list(ws: &Workspace) -> Result<List> {
    let text = std::fs::read_to_string(ws.path(LIST)).with_context(|| format!("reading {LIST}"))?;
    List::parse(&text).with_context(|| format!("parsing {LIST}"))
}

pub fn run(ws: &Workspace) -> Result<Vec<String>> {
    Ok(list::problems(&measure_all(ws)?, &read_list(ws)?))
}

/// Writes the list again. It returns the rows it refuses to loosen, and then
/// writes nothing. Without a list it writes the first one; `compare` is what
/// stops a pull request from doing that to get rid of the old one.
pub fn update(ws: &Workspace) -> Result<Vec<String>> {
    let new = List::of(&measure_all(ws)?);
    if ws.path(LIST).exists() {
        let looser = list::looser(&read_list(ws)?, &new);
        if !looser.is_empty() {
            return Ok(looser);
        }
    }
    std::fs::write(ws.path(LIST), new.render()).with_context(|| format!("writing {LIST}"))?;
    println!("{LIST}: {} rows", new.len());
    Ok(Vec::new())
}

/// The rows of the list that are looser than at `revision`, where a pull
/// request started.
pub fn compare(ws: &Workspace, revision: &str) -> Result<Vec<String>> {
    let Some(text) = source::at_revision(ws, revision, LIST)? else {
        return Ok(Vec::new());
    };
    let base = List::parse(&text).with_context(|| format!("parsing {LIST} at {revision}"))?;
    Ok(list::looser(&base, &read_list(ws)?))
}
