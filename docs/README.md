# Documents

The rules for changing this repository are in [CLAUDE.md](../CLAUDE.md). The design is one file per section: read the ones your change touches.

## I want to ...

| I want to | Read |
| --- | --- |
| build and check the client | [contributing.md](contributing.md#developer-setup) |
| open a pull request | [contributing.md](contributing.md#pull-requests) |
| change a screen | [design/](design/README.md) |
| add a crate or a dependency | [architecture/02-crates.md](architecture/02-crates.md), `xtask/layers.toml` |
| add or change a message type | [architecture/05-protocol.md](architecture/05-protocol.md), `scripts/update-protocol.sh` |
| cut a release | [releasing.md](releasing.md) |
| know why something is so | [decisions/](decisions/README.md) |
| understand a strange failure | [gotchas/](gotchas/README.md) |
| see what is missing compared with the current client | [parity.md](parity.md) |

## Guides

- [contributing.md](contributing.md): set up, build, test, open a pull request.
- [releasing.md](releasing.md): how a release is built, signed and offered.

## Reference

- [architecture/](architecture/README.md): the design, section by section, and the subjects in depth (session, platform, voice, screen share).
- [parity.md](parity.md): every feature of the current client and its state here.
- [measurements.md](measurements.md): the performance budgets as measured.

## Records

- [decisions/](decisions/README.md): one file per decision.
- [gotchas/](gotchas/README.md): one file per problem, with its cause and fix.
- [design/](design/README.md): one file per screen, with its pictures.

## History

- [history/](history/README.md): plans and reports that are no longer kept up to date.
