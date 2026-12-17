//! Repository checks for OwnCord-GPUI (`cargo xtask <check>`).
//!
//! The rules come from `docs/architecture.md` section 2.4. Each check has a
//! pure core that the unit tests exercise and a thin driver that reads the
//! workspace.

mod clippy_config;
mod deps;
mod egress;
mod patches;
mod source;
mod unsafe_check;
mod workspace;

use std::process::ExitCode;

use anyhow::Result;

/// A check returns the problems it found.
type Check = fn(&workspace::Workspace) -> Result<Vec<String>>;

const USAGE: &str = "usage: cargo xtask [all|check-deps|check-unsafe|check-egress|check-clippy-config|check-patches]";

fn main() -> ExitCode {
    let arg = std::env::args().nth(1).unwrap_or_else(|| "all".to_owned());
    let checks: Vec<(&str, Check)> = vec![
        ("check-deps", deps::run),
        ("check-unsafe", unsafe_check::run),
        ("check-egress", egress::run),
        ("check-clippy-config", clippy_config::run),
        ("check-patches", patches::run),
    ];
    let selected: Vec<_> = match arg.as_str() {
        "all" => checks,
        "-h" | "--help" | "help" => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        name => checks.into_iter().filter(|(n, _)| *n == name).collect(),
    };
    if selected.is_empty() {
        eprintln!("unknown check `{arg}`\n{USAGE}");
        return ExitCode::from(2);
    }
    let ws = match workspace::Workspace::load() {
        Ok(ws) => ws,
        Err(err) => {
            eprintln!("xtask: cannot read the workspace: {err:#}");
            return ExitCode::FAILURE;
        }
    };
    let mut failed = false;
    for (name, check) in selected {
        match check(&ws) {
            Ok(problems) if problems.is_empty() => println!("{name}: ok"),
            Ok(problems) => {
                failed = true;
                eprintln!("{name}: {} problem(s)", problems.len());
                for p in problems {
                    eprintln!("  - {p}");
                }
            }
            Err(err) => {
                failed = true;
                eprintln!("{name}: error: {err:#}");
            }
        }
    }
    if failed {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}
