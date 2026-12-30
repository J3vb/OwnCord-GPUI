"""One private desktop per client: an X display, a window manager, a session
bus, a keyring and a sound server, and the pointer, keyboard and eyes that
drive the app on it. Nothing of it touches the user's own desktop."""

import io
import os
import signal
import subprocess
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

from PIL import Image, ImageChops, ImageGrab, ImageOps

WIDTH, HEIGHT = 1280, 800

# No decorations and every window maximized, so both apps get the same pixels.
OPENBOX = """<?xml version="1.0" encoding="UTF-8"?>
<openbox_config xmlns="http://openbox.org/3.4/rc">
  <applications>
    <application type="normal" class="*">
      <decor>no</decor><maximized>yes</maximized>
    </application>
  </applications>
</openbox_config>
"""

_running = []


def spawn(args, env, log, stdin=subprocess.DEVNULL, cwd=None, pass_fds=()):
    """Starts a process in a group of its own, so that all its children can be
    stopped with it."""
    with open(log, "ab") as out:
        proc = subprocess.Popen(
            args, env=env, cwd=cwd, stdin=stdin, stdout=out, stderr=out,
            start_new_session=True, pass_fds=pass_fds,
        )
    _running.append(proc)
    return proc


def stop(proc, patience=5.0):
    def send(sig):
        try:
            os.killpg(proc.pid, sig)
        except (ProcessLookupError, PermissionError):
            pass

    send(signal.SIGTERM)
    try:
        proc.wait(patience)
    except subprocess.TimeoutExpired:
        pass
    send(signal.SIGKILL)
    proc.wait()
    if proc in _running:
        _running.remove(proc)


def stop_all():
    for proc in reversed(list(_running)):
        stop(proc, patience=2.0)


def wait_for(what, check, seconds, log=None):
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        value = check()
        if value:
            return value
        time.sleep(0.05)
    tail = ""
    if log and Path(log).exists():
        lines = Path(log).read_text(errors="replace").splitlines()
        tail = "\n" + "\n".join(lines[-15:])
    raise RuntimeError(f"gave up waiting for {what} after {seconds} s{tail}")


class Desk:
    def __init__(self, root):
        self.root = Path(root)
        self.home = self.root / "home"
        run = self.root / "run"
        self.home.mkdir(parents=True)
        run.mkdir(mode=0o700)
        self.env = self._environment(run)
        self.app = None
        self._display()
        self._session(run)

    def _environment(self, run):
        env = dict(os.environ)
        for name in list(env):
            if name.lower().endswith("_proxy") or name in ("WAYLAND_DISPLAY", "PULSE_SERVER"):
                del env[name]
        env.update(
            HOME=str(self.home),
            XDG_CONFIG_HOME=str(self.home / ".config"),
            XDG_DATA_HOME=str(self.home / ".local/share"),
            XDG_CACHE_HOME=str(self.home / ".cache"),
            XDG_STATE_HOME=str(self.home / ".local/state"),
            XDG_RUNTIME_DIR=str(run),
            GTK_THEME="Adwaita:dark",
        )
        lavapipe = Path("/usr/share/vulkan/icd.d/lvp_icd.json")
        if lavapipe.exists():
            env["VK_ICD_FILENAMES"] = str(lavapipe)
        return env

    def _display(self):
        read, write = os.pipe()
        log = self.root / "xvfb.log"
        spawn(
            ["Xvfb", "-displayfd", str(write), "-screen", "0",
             f"{WIDTH}x{HEIGHT}x24", "-nolisten", "tcp"],
            self.env, log, pass_fds=(write,),
        )
        os.close(write)
        with os.fdopen(read) as pipe:
            number = pipe.readline().strip()
        if not number:
            raise RuntimeError(f"Xvfb did not start, see {log}")
        self.display = f":{number}"
        self.env["DISPLAY"] = self.display
        rc = self.root / "openbox.xml"
        rc.write_text(OPENBOX)
        spawn(["openbox", "--config-file", str(rc)], self.env, self.root / "openbox.log")

    def _session(self, run):
        bus = run / "bus"
        spawn(["dbus-daemon", "--session", "--nofork", f"--address=unix:path={bus}"],
              self.env, self.root / "dbus.log")
        wait_for("the session bus", bus.exists, 10)
        self.env["DBUS_SESSION_BUS_ADDRESS"] = f"unix:path={bus}"
        keyring = spawn(
            ["gnome-keyring-daemon", "--foreground", "--unlock", "--components=secrets"],
            self.env, self.root / "keyring.log", stdin=subprocess.PIPE,
        )
        keyring.stdin.write(b"side-by-side")
        keyring.stdin.close()
        # A silent speaker and a tone for a microphone, so calls have both.
        spawn(
            ["pulseaudio", "-n", "--exit-idle-time=-1", "--daemonize=no",
             "-L", "module-native-protocol-unix",
             "-L", "module-null-sink sink_name=out",
             "-L", "module-sine-source source_name=mic frequency=440",
             "-L", "module-always-sink"],
            self.env, self.root / "pulse.log",
        )
        wait_for("the sound server", (run / "pulse/native").exists, 10, self.root / "pulse.log")
        for what, name in (("sink", "out"), ("source", "mic")):
            subprocess.run(["pactl", f"set-default-{what}", name], env=self.env, check=True)

    def start_app(self, binary):
        log = self.root / "app.log"
        self.app = spawn([str(binary)], self.env, log, cwd=self.home)
        wait_for("the app's window", self.window, 30, log)
        self.settle(timeout=10)

    def window(self):
        if self.app.poll() is not None:
            tail = (self.root / "app.log").read_text(errors="replace")[-2000:]
            raise RuntimeError(f"the app stopped with code {self.app.returncode}:\n{tail}")
        return self._xdotool("search", "--onlyvisible", "--name", "OwnCord", check=False).strip()

    def _xdotool(self, *args, check=True):
        done = subprocess.run(
            ["xdotool", *map(str, args)], env=self.env, check=check,
            capture_output=True, text=True, timeout=30,
        )
        return done.stdout

    def key(self, *keys):
        for one in keys:
            self._xdotool("key", "--delay", 30, one)

    def type(self, text):
        self._xdotool("type", "--delay", 8, "--", text)

    def move(self, x, y):
        # A negative place counts from the right or the bottom edge.
        self._xdotool("mousemove", x if x >= 0 else WIDTH + x, y if y >= 0 else HEIGHT + y)

    def click(self, x, y, button=1):
        self.move(x, y)
        time.sleep(0.08)
        self._xdotool("mousedown", button)
        time.sleep(0.05)
        self._xdotool("mouseup", button)

    def wheel(self, x, y, notches):
        self.move(x, y)
        self._xdotool("click", "--repeat", abs(notches), "--delay", 15, 4 if notches < 0 else 5)

    def picture(self):
        return ImageGrab.grab(xdisplay=self.display).convert("RGB")

    def settle(self, timeout=3.0):
        """Waits until the screen stops changing. A blinking caret or an
        animated emoji moves too few pixels to count."""
        end = time.monotonic() + timeout
        before = self.picture()
        while time.monotonic() < end:
            time.sleep(0.25)
            now = self.picture()
            changed = ImageChops.difference(before, now).convert("L").point(lambda v: 255 * (v > 8))
            if changed.histogram()[255] < WIDTH * HEIGHT * 0.004:
                return
            before = now

    def find(self, phrase, region=None, exact=False):
        """The middle of the first place where the phrase is on screen, or
        None. `region` is (left, top, right, bottom); `exact` minds capitals."""
        left, top, right, bottom = region or (0, 0, WIDTH, HEIGHT)
        greys = readings(self.picture().crop((left, top, right, bottom)))
        # Most text reads at once; the rest is tried larger, all side by side.
        for batch, scale in ((greys[:1], 1), (greys, 2)):
            with ThreadPoolExecutor(len(batch)) as pool:
                read = list(pool.map(read_lines, batch, [scale] * len(batch)))
            for lines in read:
                for line in lines:
                    hit = match(line, phrase, exact)
                    if hit:
                        return left + hit[0], top + hit[1]
        return None


def readings(shot):
    """Grey pictures to read, the plainest first. White text on a coloured
    button shows in the darkest channel, dark text on an orange one in the
    red channel turned around, dim text only once brightened."""
    grey = shot.convert("L")
    red, green, blue = shot.split()
    return [
        grey,
        ImageChops.darker(ImageChops.darker(red, green), blue),
        ImageOps.invert(red),
        grey.point(lambda v: min(255, v * 5 // 2)),
    ]


def read_lines(grey, scale=1):
    """The lines of light text on a dark grey picture, each a list of (word,
    left, top, width, height) in the picture's own pixels."""
    grey = ImageOps.invert(grey)
    grey = grey.resize((grey.width * scale, grey.height * scale), Image.LANCZOS)
    data = io.BytesIO()
    grey.save(data, "PNG")
    done = subprocess.run(
        ["tesseract", "stdin", "stdout", "--psm", "11", "tsv"], input=data.getvalue(),
        capture_output=True, check=True, env=dict(os.environ, OMP_THREAD_LIMIT="1"),
    )
    lines = {}
    for row in done.stdout.decode(errors="replace").splitlines()[1:]:
        cells = row.split("\t")
        if len(cells) == 12 and cells[0] == "5" and cells[11].strip():
            box = [int(v) // scale for v in cells[6:10]]
            lines.setdefault(tuple(cells[2:5]), []).append((cells[11], *box))
    return sorted(lines.values(), key=lambda words: (words[0][2], words[0][1]))


def match(words, phrase, exact):
    text = " ".join(word[0] for word in words)
    hay, needle = (text, phrase) if exact else (text.lower(), phrase.lower())
    start = hay.find(needle)
    if start < 0:
        return None
    end, at, hit = start + len(needle), 0, []
    for word in words:
        if at < end and at + len(word[0]) > start:
            hit.append(word)
        at += len(word[0]) + 1
    left = min(word[1] for word in hit)
    right = max(word[1] + word[3] for word in hit)
    top = min(word[2] for word in hit)
    bottom = max(word[2] + word[4] for word in hit)
    return (left + right) // 2, (top + bottom) // 2
