# OwnCord-GPUI

A native desktop client for [OwnCord](https://github.com/J3vb/OwnCord), for Windows and Linux. It is written in Rust with [GPUI](https://github.com/zed-industries/gpui).

Nearly every feature of the current client is built. Some still have gaps, and [docs/parity.md](docs/parity.md) lists them. There is no release yet. The supported OwnCord client is the Tauri app in [J3vb/OwnCord](https://github.com/J3vb/OwnCord).

## Build

`rustup` picks up the Rust version from `rust-toolchain.toml`. The system packages are listed under [developer setup](docs/architecture.md#18-developer-setup). Then, in a Bash shell (Git Bash on Windows):

```sh
eval "$(bash scripts/webrtc-toolchain.sh)"
cargo run --release -p owncord-app
```

The script downloads the libwebrtc build that voice and video need and checks its hash. On Linux it may also install packages and clang 21 with `sudo`.

## Docs

- [docs/architecture.md](docs/architecture.md): how the client is designed.
- [docs/parity.md](docs/parity.md): what is built compared with the current client.
- [CONTRIBUTING.md](CONTRIBUTING.md): how to change something.

## Licence

[AGPL-3.0](LICENSE), the same as OwnCord.
