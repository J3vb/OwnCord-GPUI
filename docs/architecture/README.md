# OwnCord native desktop client: architecture

A desktop client for OwnCord, written in Rust with GPUI for Windows and Linux.
It is being built to become the OwnCord desktop client, with the same features
as the current desktop client except the items listed as non-goals. Nearly all
of them are built; `docs/parity.md` says what is missing. The plan of the spike
that came before is in `docs/history/spike-plan.md`. The port of the current
client's Rust modules is done.

Status: baseline revised 2026-12-16 after the architecture and concurrency
reviews; the full build is under way.

The design is self-contained: requirement IDs (`TLS-1`, `KEY-5`, ...) are
defined in section 7, budget IDs (`B1`..`B13`) in section 1. Two companions are
kept current: `docs/parity.md` (every feature of the current desktop client and
its status here) and the gotchas (every problem hit). The wire protocol
reference is OwnCord's `docs/protocol.md` and `docs/api.md` at the pinned
commit (section 5). The picture of the whole system is in
[section 2.1](02-crates.md#21-system-context).

## Sections

"Section 4.7" in a comment or a document means the heading with that number.

| No. | File | What it holds |
| --- | --- | --- |
| 1 | [01-goals.md](01-goals.md) | goals, non-goals, quality bar and budgets |
| 2 | [02-crates.md](02-crates.md) | system context, repository layout, crates, dependency rules |
| 3 | [03-runtime.md](03-runtime.md) | threads, the bridge, queues, cancellation, teardown, shutdown |
| 4 | [04-state.md](04-state.md) | state model, deltas, connection, outbox, navigation, profiles |
| 5 | [05-protocol.md](05-protocol.md) | sources of truth, envelope, versioning, frame handling |
| 6 | [06-errors.md](06-errors.md) | error types, what the user sees, retries, panics |
| 7 | [07-security.md](07-security.md) | pinning, secrets, voice E2EE, untrusted content |
| 8 | [08-performance.md](08-performance.md) | performance architecture |
| 9 | [09-media.md](09-media.md) | voice engine, audio, video, capture |
| 10 | [10-ui.md](10-ui.md) | app shell, navigation, theming, i18n, settings, keyboard |
| 11 | [11-storage.md](11-storage.md) | what is stored where, migrations, encryption at rest |
| 12 | [12-testing.md](12-testing.md) | tests, CI, review roles |
| 13 | [13-release.md](13-release.md) | build, release and update |
| 14 | [roadmap](../history/roadmap.md) | the phases, kept for the record |
| 15 | [decisions](../decisions/README.md) | one file per decision (`D-nnn`, `O-nn`) |
| 16 | [gotchas](../gotchas/README.md) | what a gotcha entry holds and when to add one |
| 17 | (above) | the reuse map: the port is done |
| 18 | [contributing](../contributing.md) | developer setup |

## Subjects in depth

- [session.md](session.md): tasks, queues, locks and ordering of the session.
- [platform.md](platform.md): single instance, deep links, tray, notifications.
- [voice.md](voice.md): the voice engine; its audio is in
  [voice-audio.md](voice-audio.md), its video in [voice-video.md](voice-video.md).
- [screen-share.md](screen-share.md): the screen share pipeline.

## Changing the design

A PR that changes the design edits the section file it changes, and the subject
file if one covers it, and adds a decision in `docs/decisions/`. A screen is a
file in `docs/design/`.
