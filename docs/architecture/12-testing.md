# 12. Testing and review architecture

| Layer | Tool | Runs |
| --- | --- | --- |
| Unit | `cargo nextest`, tokio paused time for every timer | every PR, both OS |
| Property | `proptest` (addresses, envelopes, markup, seq handling, delta merge vs unmerged, backoff bounds, pin store model) | PR (256 cases), nightly (10k) |
| Settling | Random walks on the fake server (messages, marks, DMs, another device, cuts, restarts), then the session that stayed next to a fresh sign-in of the same account (`owncord-core/tests/settles.rs`) | PR (30 fixed seeds), nightly (2,000 new ones) |
| Concurrency | A property test for the accumulator; fake-server interleaving tests | every PR |
| Protocol contract | Fixture replay (decode, type flips, c2s key sets, coverage meter) | every PR |
| Session | Scripted fake server through the real session: fresh connect, resume, replay with stalled reducer (500 sequenced frames, socket cut, every seq applied once; once with `replay_source: "buffer"` and once with `"none"` and a lower server seq), cseq gap and first cseq, `SERVER_BUSY`, `server_restart`, self-replace, auth failure, epoch refusal, wake, half-open, oversize frames, focus during reconnect, outbox across resync, teardown during in-flight `voice_token` | every PR |
| Integration | Real OwnCord server built at the pinned commit, one per test (`owncord-realserver-tests`, `scripts/realserver.sh`, D-32): TLS pin flow, sign-in with TOTP, fan-out, resume after a cut, call ownership across devices, teardown with an in-flight `voice_token`, a used account and the recorded shapes the fake is held to (D-262); at the end of a scenario each device still connected is compared with a fresh sign-in (`harness/settled.rs`); a device that stays through a random walk of cuts, restarts and sleep (`scenarios/long_run.rs`: one round in a PR, twenty minutes with a new seed in the nightly) | PR (Linux); nightly three passes at the pin plus one against OwnCord `dev` head |
| Voice | E2EE golden vectors (PR); a call and app sounds on a real PulseAudio (`owncord-voice/tests/pulseaudio_linux.rs`, PR); local LiveKit join with synthetic audio (path-filtered); interop with the current client and call-move between the two clients, both ways, Linux and Windows (`tests/interop`, `.github/workflows/interop.yml`, D-58: path-filtered PR, nightly, manual gate) | as listed |
| Wired | The app's own actions over a running client, with a fake server and a fake voice engine; a guard names an action no test calls (`app/owncord-app/tests/wired/`, D-558) | every PR |
| UI | `#[gpui::test]`: wiring, keyboard paths, list virtualisation counters, VisiblePanes derivation | every PR |
| Visual | Golden screenshots on lavapipe, perceptual diff | off until the first release (D-461) |
| Fuzz | markup, server frames, pictures, voice clips, videos, pages of other sites, themes, deep links (`crates/owncord-text/fuzz`, `fuzz/`; D-461) | PR corpus replay (markup); nightly |
| Mutation | `cargo-mutants` sharded, score ratchets | off until the first release (D-461) |
| Perf and memory | the scroll benchmark (`app/owncord-app/examples/scroll.rs`, perf.yml); `budgets.rs` beside it and `scripts/measure-b3.sh`; `scripts/measure.sh` and `measure.ps1` (B1, B2, B7 on a release build, 10 min) | scroll gate on PRs that change the app or a crate (D-460); nightly release-build measurements on Linux and Windows runners (software rendering; those that hardly move are held to `budgets.json`); release manual |

CI: one aggregator check `ci-ok` requires fmt, clippy and tests on Linux and
Windows (with the patched crates' tests), the short checks in one job
(cargo-deny, cargo-shear, the xtask checks, the rules in `rules/`, copied code,
the protocol copy, workflow and script lint, secret scan), the real-server
scenarios, and the performance gate and voice interop when their paths changed
(D-460). The goal is under 20 minutes for a PR; D-551 has the times and what the
build cache is for. Coverage floors, the quarantine list, the mutants score and
the minimum Rust version job are off until the first release (D-461).

Review roles, each with an explicit approval line: architecture, concurrency,
security, voice, protocol, performance, design and UX. The independent reviewer
did not write the code, reads tests first and confirms a regression test fails
without the fix.

The definition of done is in [contributing](../contributing.md#definition-of-done).
