# One file per entry

Several PRs are always open at once. Entries added at the end of one shared file
conflict every time another PR merges, so new entries are files of their own.
Take the next free number; when another PR took it first, git shows a conflict on
the file and you take the next. The `O-NN.md` files are the
maintainer decisions of 2026-12-16.

A decision, `docs/decisions/D-NNN.md`:

```
# D-NNN Short title

The decision, with the types and files it names.

Reason: why, in a sentence or two.
```

A decision that replaces an older one says `Replaces D-NN`, and the older one
gets `Replaced by D-NNN` at its start.

A gotcha, `docs/gotchas/G-NNN.md`: a `# G-NNN Short title` line, then the
fields in [the gotchas README](../gotchas/README.md).

A screen, `docs/design/UI-NN.md`: a `# UI-NN Short title` line, then
the picture if there is one and the details a builder needs, as in
the files of `docs/design/`.

`cargo xtask check-docs` checks the title, the `Reason:` and the fields.
