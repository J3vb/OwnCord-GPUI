# Both clients side by side

Starts one test server, signs the current client (J3vb/OwnCord) and this one in
with the same account and window size, walks a list of scenes and writes one
picture per scene with both clients to `target/side-by-side/`. Everything runs
on private X displays, so nothing appears on your own screen. Linux x86-64.

```
eval "$(scripts/webrtc-toolchain.sh)"              # once per shell, for the build
scripts/side-by-side/run.py                        # every scene, several minutes
scripts/side-by-side/run.py main settings-voice    # picked scenes, under a minute
scripts/side-by-side/run.py settings               # every scene that starts so
scripts/side-by-side/run.py --list
```

It needs what `scripts/realserver.sh` needs, and:

```
sudo apt-get install xvfb openbox xdotool dbus gnome-keyring pulseaudio \
  pulseaudio-utils libasound2-plugins mesa-vulkan-drivers tesseract-ocr \
  python3-pil python3-requests python3-websockets libwebkit2gtk-4.1-0 libgtk-3-0 \
  libayatana-appindicator3-1 gstreamer1.0-plugins-good gstreamer1.0-plugins-bad
```

- The Rust client is built from this checkout (release), or give `--rust`.
- The current client is the released package (`CURRENT_RELEASE` in `run.py`),
  downloaded and checked against the release's checksums, or give `--current`.
- The server is the one `scripts/realserver.sh build` makes. It is filled once
  and reused for six hours (`--fresh` fills it anew). It listens on
  `127.0.0.1:8543`, its LiveKit on 9543.
- A picture says `SCENE NOT REACHED` when the text the scene waits for never
  showed, and the run ends with code 1. A run that breaks off leaves the last
  screen and log of that client in `~/.cache/owncord-side-by-side/`.

## Adding or fixing a scene

`scenes.py` lists them; its top says what a step can be. Name a text where you
can (`("on", "Privacy")`): it works wherever a client puts it. Icons need
coordinates, so a screen that moves may need new ones. When this client gets a
screen's layout from the current one, drop that scene's `rust=` steps.
A step `("others", "join", "General", "bob")` lets other test people ring or join
a call; `others.py` says what they can do.

## Words

`texts.py <OwnCord checkout>` lists the current client's texts that appear
nowhere in this client's source. It compares strings, not screens: check a hit
before you act on it.
