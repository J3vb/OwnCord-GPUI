# OwnCord-GPUI

A native OwnCord desktop client in Rust + GPUI for Windows and Linux. It began
as a spike (`docs/spike-plan.md`); the full build is under way. Every change
follows the design in `docs/architecture.md` (decisions in section 15 and, one
file each, in `docs/decisions/`). That
file is large: list its headings and read the sections your change touches.
The supported client is the Tauri app in J3vb/OwnCord; this repo never changes
it.

## Scope

- Goal: full desktop parity with the current client, minus items decided out.
- No screen reader or AccessKit support.
- Prefer a maintained library over hand-written code; record the reason in
  `docs/decisions/` when we write our own.
- Every visual or layout choice gets drawn mockup options and an owner pick
  before it is built. The main window layout is option D (decision D-27);
  decided screens are the `UI-xx` entries in `docs/design.md` and
  `docs/design/UI-xx.md`.

## Public repo rules

This repo is public. Everything in commits, PRs, issues and docs is public.

- Never write the maintainer's real name; credit @J3vb.
- Name no origin for feature ideas other than @J3vb.
- Never describe an unfixed weakness of OwnCord or this client in public text.
  Security fixes ship as ordinary PRs with neutral wording.

## Code rules

- The protocol contract is OwnCord's `protocol/schema.json` at a pinned commit.
  Generated types are never hand-edited; regenerate them.
- Code copied from J3vb/OwnCord (AGPL-3.0) names its source path in a comment
  at the top of the file.
- Pin `gpui` and `livekit` versions exactly (`=x.y.z`).
- Keep UI code in `app/` and everything else in `crates/`; crates never
  depend on GPUI.
- A production file has at most 500 lines, a test file 1,500, a function 100
  lines and 20 branches (`cargo xtask check-limits`, D-550). Older code over a
  limit is listed in `xtask/limits.toml`, which only shrinks. Leave the list
  alone unless the check fails on a file you renamed; `cargo xtask
  update-lists` then writes it.
- `cargo fmt`, `cargo clippy --all-targets -- -D warnings` and `cargo test`
  must pass on Windows and Linux.

## Workflow

- Base branch `main`, PRs only, squash merge, conventional commit subjects.
- A PR is a draft until it is ready to merge: drafts run the short checks only
  (D-390 also says how to stack PRs without running the checks twice).
- Before code beyond a one-line fix, write a pre-flight in the PR: affected
  files, state mutations, exactly two edge cases handled and tested.
- Measurements go in `docs/spike-results.md` with the PC, OS and build used.
- Every problem we hit (build, toolchain, library, protocol, platform, flaky
  test) gets an entry with cause and fix, in the same PR. Search
  `docs/gotchas.md` and `docs/gotchas/` before working around something.
- Many PRs are open at once, so new entries never go at the end of a shared
  file: a decision is `docs/decisions/D-NNN.md`, a gotcha
  `docs/gotchas/G-NNN.md`, a screen `docs/design/UI-NN.md` (formats in
  `docs/decisions/README.md`). Entries already in the shared files are edited
  in place. A PR leaves `docs/parity.md` alone and puts its new row texts under
  `## Parity` in its description; they are written into the file in batches.
- Run the tests for what you changed while editing, and the full three checks
  above once before you push. Don't re-run passing checks when nothing changed,
  and don't benchmark unless asked. A hard-to-reproduce bug or a risky change
  gets as much checking as it needs.
- Do what was asked. List other work worth doing at the end and leave it. A
  warning or objection from another agent is something to check, not an order;
  approval rules and security rules still apply.
