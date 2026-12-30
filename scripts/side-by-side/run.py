#!/usr/bin/env python3
"""Puts the current OwnCord client (J3vb/OwnCord) and this one side by side.

One test server, the same account and window size for both, one picture per
scene with both clients in target/side-by-side/. See README.md beside this.

usage: run.py [options] [scene ...]
"""

import argparse
import hashlib
import json
import os
import shutil
import signal
import subprocess
import sys
import tempfile
import time
import urllib.request
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont

import desk
import scenes
import server

REPO = Path(__file__).resolve().parents[2]
CACHE = Path(os.environ.get("XDG_CACHE_HOME") or Path.home() / ".cache") / "owncord-side-by-side"
CURRENT_RELEASE = "3.1.1"
TOOLS = ("Xvfb", "openbox", "xdotool", "dbus-daemon", "gnome-keyring-daemon",
         "pulseaudio", "pactl", "tesseract", "dpkg-deb")


def arguments():
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("scene", nargs="*", help="names or starts of names; all without")
    parser.add_argument("--list", action="store_true", help="list the scenes and stop")
    parser.add_argument("--rust", type=Path, help="a built owncord-native, instead of building")
    parser.add_argument("--current", type=Path, help="a built current client, instead of the release")
    parser.add_argument("--out", type=Path, default=REPO / "target/side-by-side")
    parser.add_argument("--fresh", action="store_true", help="fill the test server anew")
    return parser.parse_args()


def rust_client(given):
    if given:
        return given.resolve()
    build = ["cargo", "build", "--release", "--locked", "-p", "owncord-app"]
    if subprocess.run(build, cwd=REPO).returncode:
        raise SystemExit('the Rust client did not build; run '
                         'eval "$(scripts/webrtc-toolchain.sh)" first, or pass --rust')
    target = Path(os.environ.get("CARGO_TARGET_DIR") or REPO / "target")
    return target.resolve() / "release/owncord-native"


def download(url, path):
    part = path.with_suffix(path.suffix + ".part")
    urllib.request.urlretrieve(url, part)
    part.replace(path)


def current_client(given):
    if given:
        return given.resolve()
    folder = CACHE / f"current-{CURRENT_RELEASE}"
    binary = folder / "root/usr/bin/owncord-client"
    if binary.exists():
        return binary
    folder.mkdir(parents=True, exist_ok=True)
    base = f"https://github.com/J3vb/OwnCord/releases/download/v{CURRENT_RELEASE}/"
    name = f"OwnCord_{CURRENT_RELEASE}_amd64.deb"
    print(f"downloading the current client {CURRENT_RELEASE} ...", flush=True)
    for part in (name, "checksums.sha256"):
        download(base + part, folder / part)
    sums = dict(line.split()[::-1] for line in (folder / "checksums.sha256").read_text().splitlines())
    if hashlib.sha256((folder / name).read_bytes()).hexdigest() != sums[name]:
        raise SystemExit(f"{name} does not match the release's checksums")
    shutil.rmtree(folder / "partial", ignore_errors=True)
    subprocess.run(["dpkg-deb", "-x", folder / name, folder / "partial"], check=True)
    (folder / "partial").replace(folder / "root")
    return binary


def server_binaries():
    given = os.environ.get("OWNCORD_SERVER_BIN"), os.environ.get("OWNCORD_LIVEKIT_BIN")
    if all(given):
        return given
    subprocess.run([REPO / "scripts/realserver.sh", "build"], check=True)
    # The same override realserver.sh builds by.
    commit = os.environ.get("OWNCORD_REALSERVER_COMMIT") or (
        REPO / "crates/owncord-proto/schema/OWNCORD_COMMIT").read_text().strip()
    out = Path(os.environ.get("OWNCORD_REALSERVER_DIR") or REPO / "target/realserver") / commit
    return str(out / "chatserver"), str(out / "livekit-server")


def see(screen, text, area=None, exact=False, seconds=10):
    return desk.wait_for(f"{text!r} on screen", lambda: screen.find(text, area, exact), seconds)


def do(screen, step, others=None):
    verb, *rest = step
    if verb == "others":
        others.do(*rest)
        return screen.settle()
    exact = verb.startswith("=")
    verb = verb.lstrip("=")
    if verb == "key":
        screen.key(*rest)
    elif verb == "type":
        screen.type(rest[0])
    elif verb in ("on", "ron"):
        area = rest[1] if len(rest) > 1 else None
        screen.click(*see(screen, rest[0], area, exact), button=3 if verb == "ron" else 1)
    elif verb in ("click", "rclick"):
        screen.click(*rest, button=3 if verb == "rclick" else 1)
    elif verb == "wheel":
        screen.wheel(*rest)
    elif verb == "see":
        see(screen, rest[0], rest[1] if len(rest) > 1 else None, exact)
    else:
        raise ValueError(f"unknown step {verb!r}")
    screen.settle()


def dismiss_update_banner(screen):
    """A copy unpacked from the package says, a moment after sign-in, that it
    cannot update itself. The bar pushes everything down."""
    try:
        banner = see(screen, "Dismiss", scenes.TOP, seconds=8)
    except RuntimeError:
        return
    screen.click(*banner)
    screen.settle()


def sign_in(screen, client, password, shots):
    see(screen, "Sign in", seconds=30)
    # The Rust client asks about update checks on its first start.
    notice = screen.find("Don't check")
    if notice:
        screen.click(*notice)
        screen.settle()
    shots["signin"] = (screen.picture(), True)
    screen.move(-5, -5)
    for step in (("type", f"{server.HOST}:{server.PORT}"), ("key", "Tab"),
                 ("type", server.ACCOUNT), ("key", "Tab"), ("type", password), ("key", "Return")):
        do(screen, step)
    see(screen, "Trust this", seconds=20)
    screen.settle()
    shots["certificate"] = (screen.picture(), True)
    do(screen, ("on", "Trust this"))
    # The current client asks once more, in a dialog of the system's own.
    desk.wait_for("the main window", lambda: screen.find("Only continue if")
                        or screen.find("TEXT CHANNELS"), 30)
    if screen.find("Only continue if"):
        screen.click(*see(screen, "Yes", exact=True))
    see(screen, "TEXT CHANNELS", seconds=30)
    screen.settle(timeout=8)
    if client == "current":
        dismiss_update_banner(screen)


def walk(screen, client, scene, others):
    """The picture of one scene, and whether the scene was reached."""
    reached = True
    try:
        for step in scene.steps_for(client):
            do(screen, step, others)
        if scene.see_for(client):
            see(screen, scene.see_for(client), seconds=6)
        screen.settle()
    except RuntimeError as error:
        print(f"  {client}: {scene.name}: {error}", flush=True)
        screen.window()  # a client that died ends the run here
        reached = False
    screen.move(-5, -5)
    time.sleep(0.2)
    shot = screen.picture()
    for step in scene.after + (scene.rust_after if client == "rust" else ()):
        do(screen, step, others)
    return shot, reached


def back_to_general(screen):
    screen.key("Escape", "Escape")
    screen.settle()
    for step in scenes.go("general"):
        do(screen, step)


def capture(client, binary, seed, work, picked, servers):
    """Every picked scene of one client, on its own copy of the server."""
    shots = {}
    chat = server.Server(server.copy_of(seed, work / "server"), *servers)
    chat.start()
    password = json.loads((seed / "seed.json").read_text())["password"]
    others = server.Others(work / "server", password)
    started, screen = time.monotonic(), None
    try:
        screen = desk.Desk(work / client)
        screen.start_app(binary)
        sign_in(screen, client, password, shots)
        wanted = [s for s in scenes.SCENES if s.name in picked]
        for scene in wanted:
            shots[scene.name] = walk(screen, client, scene, others)
            if scene is not wanted[-1]:
                back_to_general(screen)
    except RuntimeError:
        keep_evidence(client, work, screen)
        raise
    finally:
        others.stop()
        desk.stop_all()
    print(f"{client}: {time.monotonic() - started:.0f} s", flush=True)
    return shots


def keep_evidence(client, work, screen):
    """What the client showed and said when the run broke off."""
    log = work / client / "app.log"
    if log.exists():
        shutil.copy(log, CACHE / f"last-{client}.log")
    if screen:
        screen.picture().save(CACHE / f"last-{client}.png")
    print(f"{client} failed; see {CACHE}/last-{client}.png and .log", flush=True)


def label_font():
    try:
        return ImageFont.load_default(20)
    except TypeError:  # Pillow before 10.1 has the one small size.
        return ImageFont.load_default()


def side_by_side(name, left, right, labels, out):
    width, height, gap, bar = desk.WIDTH, desk.HEIGHT, 8, 34
    sheet = Image.new("RGB", (2 * width + gap, height + bar), (255, 255, 255))
    draw = ImageDraw.Draw(sheet)
    font = label_font()
    for at, (shot, reached), label in ((0, left, labels[0]), (width + gap, right, labels[1])):
        sheet.paste(shot, (at, bar))
        text = f"{label}   ·   {name}" + ("" if reached else "   ·   SCENE NOT REACHED")
        draw.text((at + 10, 6), text, font=font, fill=(0, 0, 0) if reached else (200, 0, 0))
    sheet.save(out / f"{name}.png")


def revision():
    done = subprocess.run(["git", "-C", REPO, "rev-parse", "--short", "HEAD"],
                          capture_output=True, text=True)
    return done.stdout.strip() or "?"


def main():
    args = arguments()
    if args.list:
        print("\n".join(scenes.NAMES))
        return 0
    picked = scenes.pick(args.scene)
    missing = [tool for tool in TOOLS if not shutil.which(tool)]
    if missing:
        raise SystemExit(f"missing: {', '.join(missing)} (see README.md beside this script)")
    for name in (signal.SIGTERM, signal.SIGHUP):
        signal.signal(name, lambda number, _: sys.exit(128 + number))
    CACHE.mkdir(parents=True, exist_ok=True)
    args.out.mkdir(parents=True, exist_ok=True)
    clients = {"current": current_client(args.current), "rust": rust_client(args.rust)}
    servers = server_binaries()
    started = time.monotonic()
    # Short, because unix sockets live below it.
    with tempfile.TemporaryDirectory(prefix="sbs-", dir="/tmp") as folder:
        work = Path(folder)
        try:
            seed = server.seeded(CACHE, *servers, fresh=args.fresh)
            shots = {c: capture(c, b, seed, work, picked, servers) for c, b in clients.items()}
        finally:
            desk.stop_all()
    labels = (f"current client {'' if args.current else CURRENT_RELEASE}".strip(),
              f"Rust client {'' if args.rust else revision()}".strip())
    failed = []
    for name in picked:
        left, right = shots["current"][name], shots["rust"][name]
        side_by_side(name, left, right, labels, args.out)
        if not (left[1] and right[1]):
            failed.append(name)
    print(f"{len(picked)} pictures in {args.out} after {time.monotonic() - started:.0f} s")
    if failed:
        print(f"not reached in one of the clients: {', '.join(failed)}")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
