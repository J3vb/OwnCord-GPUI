//! Repository checks for OwnCord-GPUI (`cargo xtask <check>`).
//!
//! The rules come from `docs/architecture/02-crates.md` section 2.4. Each check has a
//! pure core that the unit tests exercise and a thin driver that reads the
//! workspace.

#![expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "a command line tool"
)]

mod clippy_config;
mod deps;
mod docs;
mod limits;
mod manifests;
mod notices;
mod patches;
mod ratchet;
mod rules;
mod source;
mod unsafe_check;
mod unused;
mod words;
mod workspace;

use std::process::ExitCode;

use anyhow::Result;

use workspace::Workspace;

/// A check returns the problems it found.
type Check = fn(&Workspace) -> Result<Vec<String>>;

/// Every check, by the name that runs it alone.
const CHECKS: &[(&str, Check)] = &[
    ("check-deps", deps::run),
    ("check-manifests", manifests::run),
    ("check-unsafe", unsafe_check::run),
    ("check-clippy-config", clippy_config::run),
    ("check-patches", patches::run),
    ("check-limits", limits::run),
    ("check-rules", rules::run),
    ("check-docs", docs::run),
    ("check-unused", unused::run),
    ("check-words", words::run),
];

/// `compare-lists` ends with this when a list got looser, so that CI can tell
/// it from a check that did not run.
const LOOSER: u8 = 3;

const USAGE: &str = "\
usage: cargo xtask [all | <check>]           run every check, or one
       cargo xtask update-lists              write the shrink-only lists again
       cargo xtask compare-lists <revision>  end with 3 if a list got looser since
       cargo xtask copy-words <folder> <to>  write the texts of a checkout of OwnCord
       cargo xtask notices <file.json>       print the licences of the libraries as HTML";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let ws = match Workspace::load() {
        Ok(ws) => ws,
        Err(err) => {
            eprintln!("xtask: cannot read the workspace: {err:#}");
            return ExitCode::FAILURE;
        }
    };
    let passed = match args.as_slice() {
        [] | ["all"] => run_all(&ws),
        ["update-lists"] => {
            let limits = report("update-lists", limits::update(&ws));
            report("update-lists", words::update(&ws)) && limits
        }
        ["compare-lists", revision] => {
            let found = limits::compare(&ws, revision).and_then(|mut rows| {
                rows.extend(ratchet::compare(&ws, revision)?);
                rows.extend(rules::compare(&ws, revision)?);
                rows.extend(words::compare(&ws, revision)?);
                Ok(rows)
            });
            let looser = found.as_ref().is_ok_and(|rows| !rows.is_empty());
            let passed = report("compare-lists", found);
            if looser {
                return ExitCode::from(LOOSER);
            }
            passed
        }
        ["copy-words", folder, to] => report("copy-words", words::copy(folder, to)),
        ["notices", found] => match notices::run(&ws, found) {
            Ok(page) => {
                print!("{page}");
                true
            }
            Err(err) => {
                eprintln!("notices: error: {err:#}");
                false
            }
        },
        ["-h" | "--help" | "help"] => {
            println!("{USAGE}");
            true
        }
        [name] if let Some((name, check)) = CHECKS.iter().find(|(n, _)| n == name) => {
            report(name, check(&ws))
        }
        _ => {
            eprintln!("unknown arguments `{}`\n{USAGE}", args.join(" "));
            return ExitCode::from(2);
        }
    };
    if passed {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// Every check on a thread of its own, reported in order; whether all passed.
fn run_all(ws: &Workspace) -> bool {
    std::thread::scope(|scope| {
        let running: Vec<_> = CHECKS
            .iter()
            .map(|(name, check)| (name, scope.spawn(|| check(ws))))
            .collect();
        running.into_iter().fold(true, |ok, (name, check)| {
            let result = check
                .join()
                .unwrap_or_else(|_| Err(anyhow::anyhow!("the check panicked")));
            report(name, result) && ok
        })
    })
}

/// Prints what a check found; whether it passed.
fn report(name: &str, result: Result<Vec<String>>) -> bool {
    match result {
        Ok(problems) if problems.is_empty() => {
            println!("{name}: ok");
            true
        }
        Ok(problems) => {
            eprintln!("{name}: {} problem(s)", problems.len());
            for problem in problems {
                eprintln!("  - {problem}");
            }
            false
        }
        Err(err) => {
            eprintln!("{name}: error: {err:#}");
            false
        }
    }
}
