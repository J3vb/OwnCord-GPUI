# Gotchas

The files in `docs/gotchas/` record every problem met during the work so nobody
solves it twice. An entry is `docs/gotchas/G-NNN.md` with a `#` title, and may
end with an `- Area:` line. Format per entry:

```
# G-NNN Short title
- Symptom: what you see (error text, behaviour).
- Cause: why it happens.
- Fix: what to do (or the workaround and its exit condition).
- Date: YYYY-MM-DD (found); Status: open | workaround | accepted | resolved (date).
- Refs: crate versions, files, links (optional).
```

Add an entry when: a build, link, toolchain or CI problem took more than a few
minutes; a library or the protocol behaved differently from its docs or our
assumption; an upstream bug needed a workaround or pin; a platform difference
mattered; a test was flaky for a reason worth knowing. Entries describe library,
protocol and platform behaviour in neutral language. A requirement that this
repository's own code does not yet meet is written as a requirement (section 7,
`docs/architecture/07-security.md`),
not as a gotcha; its gotcha, if any, lands in the PR that meets it. A PR that
hits a problem adds the entry in the same PR; reviewers check it. Entries are
never deleted once published.

List the titles with `grep -h '^# G-' docs/gotchas/G-*.md`, and the entries of
one area with `grep -l 'Area: Protocol' docs/gotchas/G-*.md`.
