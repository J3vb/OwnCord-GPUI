# OwnCord-GPUI

A native desktop client for [OwnCord](https://github.com/J3vb/OwnCord), for Windows and Linux, with a beta for the iPhone. It is written in Rust with [GPUI](https://github.com/zed-industries/gpui).

Nearly every feature of the current client is built. Some still have gaps, and [docs/parity.md](docs/parity.md) lists them. It is an early version: the supported OwnCord client is the Tauri app in [J3vb/OwnCord](https://github.com/J3vb/OwnCord).

## Install

Get it from the [latest release](https://github.com/J3vb/OwnCord-GPUI/releases/latest). It installs beside the current client, and it says when there is a new version.

- **Windows:** `x64-setup.exe`, or `arm64-setup.exe` for Windows on ARM. Windows warns the first time, because the installer has no Windows certificate yet: choose "More info" and then "Run anyway".
- **Linux, x64, Ubuntu 22.04 or newer:** the `.deb` or the `.AppImage`.
- **iPhone, iOS 15 or newer (beta):** the `-unsigned.ipa`, which you sign with your own Apple account. [How to install it, and what it does not do yet](packaging/ios/README.md).

## Build

`rustup` picks up the Rust version from `rust-toolchain.toml`. The system packages are listed under [developer setup](docs/contributing.md#developer-setup). Then, in a Bash shell (Git Bash on Windows):

```sh
eval "$(bash scripts/webrtc-toolchain.sh)"
cargo run --release -p owncord-app
```

The script downloads the libwebrtc build that voice and video need and checks its hash. On Linux it may also install packages and clang 21 with `sudo`.

## Remove it

- **Windows:** Settings > Apps > OwnCord (Native). The uninstaller asks whether your settings, saved servers and sign-ins go too.
- **Linux:** remove the `owncord-native` package, or delete the AppImage and the `.old` file beside it. Your data stays in `~/.config/owncord-native`, `~/.local/share/owncord-native` and `~/.cache/owncord-native`, and your sign-ins in the desktop's password store. Delete those too if you don't want to come back.

## Docs

- [docs/README.md](docs/README.md): where the documents start.
- [CONTRIBUTING.md](CONTRIBUTING.md): how to change something.

## Licence

[AGPL-3.0](LICENSE), the same as OwnCord.
