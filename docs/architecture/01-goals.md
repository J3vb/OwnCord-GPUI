# 1. Goals, non-goals, quality bar

## Goals

1. Full feature parity with the current OwnCord desktop client, on Windows
   10/11 (x64, and ARM64 since the first release, D-364) and Linux x64 (Wayland
   and X11); Linux on ARM later.
2. Clearly lower memory, faster start, smoother scrolling and lower idle CPU
   than the current client on the same machine (budgets below).
3. Security equal to or stricter than the current client in every area; secrets
   never leave the Rust process and never reach a UI string, a log or disk in
   plain text.
4. Wire-compatible with OwnCord servers of the same protocol epoch, and
   interoperable with the current client in voice E2EE calls, including the
   same user on both clients at once.
5. A structure a team can extend for years: strict layers, one owner per
   concern, typed boundaries, generated protocol constants, and tests at the
   lowest layer that can catch a defect.
6. Prefer maintained libraries over hand-written code; where we write our own,
   a decision records why.

## Non-goals (decided)

- Screen reader support. We write no AccessKit code. GPUI compiles AccessKit in
  and we leave it at its defaults. Keyboard reachability, reduced motion, font
  scale and contrast options are kept: they are not screen-reader work.
- Android-only features (push, metered network, share-in, phone UI) and the
  browser client layer.
- macOS (no target, no CI). Code stays portable where it costs nothing. The
  iPhone has a trial build, not a supported client (D-715).
- The admin panel: it stays server-rendered and opens in the browser, as today.
  Inline moderation and management features are in scope.
- Embedded web content, but for one thing: YouTube's own player, on Windows
  (D-455, D-456).

## Quality bar

- Zero known defects at merge; no new hidden debt. Every `#[expect]` gives its
  reason, and no test is ignored (D-555).
- No panics in production code paths (`unwrap_used`, `expect_used`, `panic`,
  `todo`, `unimplemented`, `dbg_macro` denied); parsers also deny
  `indexing_slicing` and `arithmetic_side_effects`.
- `unsafe_code = "forbid"` everywhere except `owncord-platform` (section 2).
- Budgets (gating on mid-tier reference hardware: 4C/8T laptop, 16 GB,
  integrated GPU, 1080p 60 Hz). The table below holds them; changing a number
  is a reviewed PR with before and after data.

| ID | Budget | Target | Hard fail |
| --- | --- | --- | --- |
| B1 | Warm cold-start to usable channel list | <= 500 ms | > 800 ms |
| B1c | First frame (skeleton UI) | <= 150 ms | > 300 ms |
| B2 | Idle RSS, 1 server, 10 min | <= 150 MB | > 220 MB |
| B3 | Idle RSS, 5 live servers | <= 260 MB, <= 20 MB per extra server | > 400 MB |
| B4 | 10k-message channel with 1,000 images | <= base + 120 MB, back to base + 40 MB within 30 s of leaving | > base + 250 MB |
| B5 | Scroll frame time, 10k list, fling | p99 <= 12 ms, no frame > 33 ms | p99 > 16 ms |
| B6 | Key to glyph latency | p99 <= 25 ms | > 50 ms |
| B7 | Idle CPU, focused, nothing changing | 0 frames drawn (except caret blink) | any continuous redraw |
| B8 | Client-added voice latency | <= 60 ms | > 100 ms |
| B9 | Video frame decode-done to GPU submit (1080p) | <= 2 ms CPU; 0 allocations per frame on path A (section 9.6) | > 4 ms |
| B10 | 9 tiles x 30 fps | <= 25% of one core | > 50% |
| B11 | Reconnect to usable after a 5 s drop | <= 3 s | > 8 s |
| B12 | Installed size | <= 110 MB (D-368) | > 130 MB |
| B13 | UI cost of applying a batch of <= 100 events | <= 1 ms | > 4 ms |

CI runners render with software Vulkan, so CI gates what hardly moves there,
with ceilings close to today's numbers in `budgets.json` (D-552): B5 on a PR
that changes the app or a crate (D-460), B1, B1c, B2, B3 and B7 at night, B12 and the
installers with the packages. The other numbers are measured on release builds
(`docs/measurements.md`) and on reference machines.
