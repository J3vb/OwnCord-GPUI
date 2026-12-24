# Documents

The rules for changing this repository are in [CLAUDE.md](../CLAUDE.md). `architecture.md` is large: list its headings and read the sections you need.

## I want to ...

| I want to | Read |
| --- | --- |
| build and check the client | [developer setup](architecture.md#18-developer-setup) |
| change a screen | [design.md](design.md) and [design/](design/) |
| add a crate or a dependency | [architecture.md](architecture.md) section 2, `xtask/layers.toml` |
| add or change a message type | [architecture.md](architecture.md) section 5, `scripts/update-protocol.sh` |
| cut a release | [releasing.md](releasing.md) |
| know why something is so | [decisions/](decisions/README.md) and [architecture.md](architecture.md) section 15 |
| understand a strange failure | [gotchas.md](gotchas.md) and [gotchas/](gotchas/) |
| see what is missing compared with the current client | [parity.md](parity.md) |

## Guides

- [releasing.md](releasing.md): how a release is built, signed and offered.

## Reference

- [architecture.md](architecture.md): the design, section by section.
- [architecture-notes/platform.md](architecture-notes/platform.md): the operating system adapters.
- [architecture-notes/session.md](architecture-notes/session.md): the session.
- [architecture-notes/voice.md](architecture-notes/voice.md): the voice engine.
- [screen-share.md](screen-share.md): screen sharing.
- [parity.md](parity.md): every feature of the current client and its state here.
- [measurements.md](measurements.md): the performance budgets as measured.

## Records

- [decisions/](decisions/README.md): one file per decision.
- [gotchas/](gotchas/): one file per problem, with its cause and fix.
- [design/](design/): one file per screen, with its pictures.

## History

- [history/](history/README.md): plans and reports that are no longer kept up to date.
