## Summary

<!-- What changes and why. Conventional commit subject for the squash merge. -->

## Pre-flight

Required for anything beyond a one-line fix (CLAUDE.md, workflow).

- **Affected files:** <!-- every file created, edited or regenerated -->
- **State mutations:** <!-- each store, file, lock-guarded field, setting or keychain entry written, and who else reads it -->
- **Edge cases (exactly two, each handled and tested):**
  1. <!-- e.g. network drop mid-operation; the test that covers it -->
  2. <!-- e.g. two callers racing on the same state; the test that covers it -->

## New dependencies

Delete this section if no dependency was added or bumped. One block per crate.

- [ ] Crate, version and why a maintained library fits better than our own code (`docs/decisions/` entry if we chose our own instead)
- [ ] Maintenance: recent release, active repository
- [ ] Default features off where possible; enabled features listed and justified
- [ ] Build scripts, proc macros and downloads at build time reviewed

## Parity

New status text per `docs/parity.md` row this changes, or "none". Leave the file itself alone: it is updated in batches.

## Process

- **Built by:** <!-- "main session" or "worker", with the model tier -->
- **Review:** <!-- which reviewer and what it found. Calls, encryption, sign-in, updates and shared state across threads need opus-reviewer or fable-reviewer; docs, tests and small changes may say "none: <why>" -->

## Checks

- [ ] The checks of `docs/contributing.md` section 18 passed here
- [ ] `docs/gotchas/G-NNN.md` for every problem hit, `docs/decisions/D-NNN.md` for every decision
- [ ] Public text is neutral: no names, no description of unfixed weaknesses
