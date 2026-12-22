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
- [ ] Exact pin (`=x.y.z`) for gpui, gpui-kit, LiveKit and other pre-stable stacks
- [ ] Licence compatible with AGPL-3.0 (`cargo deny check licenses` passes without a new exception)
- [ ] Maintenance: recent release, active repository, no open advisory (`cargo deny check advisories`)
- [ ] Default features off where possible; enabled features listed and justified
- [ ] No banned crate or feature (`deny.toml`: OpenSSL, native-tls, GTK, `ring`, LiveKit TLS features)
- [ ] Allowed in this crate by `xtask/layers.toml` (`cargo xtask check-deps`)
- [ ] `cargo tree -d` reviewed: duplicates introduced are listed and accepted
- [ ] Build scripts, proc macros and downloads at build time reviewed

## Parity

New status text per `docs/parity.md` row this changes, or "none". Leave the file itself alone: it is updated in batches.

## Checks

- [ ] `cargo fmt --all -- --check`
- [ ] `cargo clippy --workspace --all-targets -- -D warnings`
- [ ] `cargo nextest run --workspace` (or `cargo test --workspace`)
- [ ] `cargo deny --all-features --locked check`
- [ ] `cargo xtask`
- [ ] `docs/gotchas/G-NNN.md` for every problem hit, `docs/decisions/D-NNN.md` for every decision
- [ ] Public text is neutral: no names, no description of unfixed weaknesses
