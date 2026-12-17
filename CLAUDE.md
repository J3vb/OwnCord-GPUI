# OwnCord-GPUI

Spike: a native OwnCord desktop client in Rust + GPUI for Windows and Linux.
The plan, scope and pass marks are in `docs/spike-plan.md`; the design every
change must follow is `docs/architecture.md` (decisions in section 15). Read
both before any work. The supported client is the Tauri app in J3vb/OwnCord;
this repo never changes it.

## Scope

- Goal: full desktop parity with the current client, minus items decided out.
- No screen reader or AccessKit support.
- Prefer a maintained library over hand-written code; record the reason in
  `docs/architecture.md` section 15 when we write our own.
- Every visual or layout choice gets drawn mockup options and an owner pick
  before it is built. The main window layout is option D (decision D-27);
  decided screens are in `docs/design.md` (UI-01 to UI-14).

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
- `cargo fmt`, `cargo clippy --all-targets -- -D warnings` and `cargo test`
  must pass on Windows and Linux.

## Workflow

- Base branch `main`, PRs only, squash merge, conventional commit subjects.
- Before code beyond a one-line fix, write a pre-flight in the PR: affected
  files, state mutations, exactly two edge cases handled and tested.
- Measurements go in `docs/spike-results.md` with the PC, OS and build used.
- Every problem we hit (build, toolchain, library, protocol, platform, flaky
  test) gets an entry in [`docs/gotchas.md`](docs/gotchas.md) with cause and
  fix, in the same PR. Read it before working around something.
