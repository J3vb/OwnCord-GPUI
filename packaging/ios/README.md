# OwnCord on the iPhone (beta)

Each release has a file `OwnCord-<version>-unsigned.ipa` for iPhones with iOS 15
or newer. It is a beta: it has the screens of the desktop app, made smaller, and
not a layout made for a phone (D-716).

It is not in the App Store. You sign the app with your own Apple account, from a
computer with Windows or macOS. A free account is enough.

## Install it

1. Download the `.ipa` from the
   [latest release](https://github.com/J3vb/OwnCord-GPUI/releases/latest).
2. Install a sideloading program on your computer, such as
   [Sideloadly](https://sideloadly.io) or [AltStore](https://altstore.io).
3. Connect the iPhone with its cable, open the `.ipa` in that program, and sign
   in there with your Apple account. The program sends your sign-in to Apple to
   sign the app. We have nothing to do with it; some people use a second Apple
   account for this.
4. On the iPhone, open Settings > General > VPN & Device Management, tap your
   account and choose to trust it.
5. From iOS 16 on, turn on Settings > Privacy & Security > Developer Mode. The
   iPhone restarts for it.

**With a free account the app stops opening after 7 days.** Install it again over
the old one, with the same account: your servers, settings and sign-ins stay. Both
programs can do that for you while the computer is on. Apple allows three such
apps at a time.

## A new version

The app says when there is one. Download its `.ipa` and install it over the old
one in the same way.

## What it does not do yet

- **Tell you about anything while it is closed.** A message or a call comes in
  only while the app is open. During a call it keeps running with the screen
  locked.
- Share your screen. You do see the screens of others.
- Show your camera while another app is in front of OwnCord. It goes off when you
  leave the app and on again when you come back.
- Show which game you play or which song you listen to.

Photos and files you save are in the Files app, under On My iPhone > OwnCord.

## Remove it

Sign out of your servers first: an iPhone can keep sign-ins after an app is gone.
Then delete the app, and its data goes with it.

## Build it on a Mac

    rustup target add aarch64-apple-ios
    eval "$(scripts/webrtc-toolchain.sh)"
    IPHONEOS_DEPLOYMENT_TARGET=15.0 cargo build --locked --release \
      -p owncord-app --bin owncord-native --target aarch64-apple-ios
    packaging/notices/make.sh third-party-notices.html
    packaging/ios/package.sh device 0.1.0 \
      target/aarch64-apple-ios/release/owncord-native third-party-notices.html out

The workflow "iPhone build" does the same, starts the app in a simulator
(`try.sh`) and looks the file over (`check.sh`).
