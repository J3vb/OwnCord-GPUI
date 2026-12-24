# One file per entry

Several PRs are always open at once. Entries added at the end of one shared file
conflict every time another PR merges, so new entries are files of their own.
Ids come from the range a lane was given.

A decision, `docs/decisions/D-NNN.md` (the older ones are rows in
`docs/architecture.md` section 15.1):

```
# D-NNN Short title

The decision, with the types and files it names.

Reason: why, in a sentence or two.
```

A decision that replaces an older one says `Replaces D-NN`, and the older one
gets `Replaced by D-NNN` at its start.

A gotcha, `docs/gotchas/G-NNN.md`: a `# G-NNN Short title` line, then the
fields of `docs/architecture.md` section 16.

A screen, `docs/design/UI-NN.md`: a `# UI-NN Short title` line, the picture,
then the details a builder needs, as in `docs/design.md`.
