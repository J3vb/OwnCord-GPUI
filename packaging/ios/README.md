# iPhone trial build

An unsigned `.ipa` to sideload (D-715). The workflow "iPhone build" makes it:
`package.sh` packs the app, `try.sh` starts it in a simulator.

## Install it

1. Download the artifact `OwnCord-<version>-unsigned.ipa` of the newest run.
2. Open it in a sideloading program, such as Sideloadly or AltStore, and sign it
   with your own Apple account. The program changes the app's id to one of yours.
3. On the iPhone, trust the account under Settings, General, VPN & Device
   Management, and turn on Settings, Privacy & Security, Developer Mode.

With a free Apple account the app stops opening after 7 days; install it again
over the old one and the data stays.

## What it does not do

No phone layout, camera, screen share, file picker, tray or notifications.

## Build it on a Mac

    rustup target add aarch64-apple-ios
    eval "$(scripts/webrtc-toolchain.sh)"
    IPHONEOS_DEPLOYMENT_TARGET=15.0 cargo build --locked --release \
      -p owncord-app --bin owncord-native --target aarch64-apple-ios
    packaging/ios/package.sh device 0.1.0 \
      target/aarch64-apple-ios/release/owncord-native out
