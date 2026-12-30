"""The one test server both clients sign in to. It is filled once and kept in
the cache; every client gets a fresh copy, so both see the same unread marks,
drafts and read state."""

import hashlib
import json
import os
import re
import secrets
import shutil
import socket
import subprocess
import sys
import time
from pathlib import Path

from desk import spawn, stop, wait_for

HOST = "127.0.0.1"
PORT = 8543
ACCOUNT = "alice"
HERE = Path(__file__).resolve().parent
# Times on screen ("Today at ...") and the seeded poll age with the content.
KEEP_SECONDS = 6 * 3600


def listening(port):
    with socket.socket() as probe:
        probe.settimeout(0.2)
        return probe.connect_ex((HOST, port)) == 0


def write_config(folder, secret):
    (folder / "data").mkdir(parents=True, exist_ok=True)
    signal_port = PORT + 1000
    (folder / "livekit.yaml").write_text(f"""port: {signal_port}
bind_addresses: ["{HOST}"]
rtc:
  tcp_port: {signal_port + 1}
  port_range_start: 40000
  port_range_end: 40400
  use_external_ip: false
  node_ip: {HOST}
keys:
  side-by-side: {secret}
""")
    (folder / "config.yaml").write_text(f"""server:
  port: {PORT}
  bind_address: "{HOST}"
  name: "OwnCord Server"
  data_dir: "data"
database:
  type: "sqlite"
  path: "data/chatserver.db"
tls:
  mode: "self_signed"
  cert_file: "data/cert.pem"
  key_file: "data/key.pem"
upload:
  storage_dir: "data/uploads"
security:
  auth_rate_limit_multiplier: 100
voice:
  livekit_url: "ws://{HOST}:{signal_port}"
  livekit_api_key: "side-by-side"
  livekit_api_secret: "{secret}"
  auto_download_livekit: false
""")


class Server:
    def __init__(self, folder, server_bin, livekit_bin):
        self.folder = Path(folder)
        self.server_bin = server_bin
        self.livekit_bin = livekit_bin
        self.procs = []

    def start(self):
        for port in (PORT, PORT + 1000):
            if listening(port):
                raise RuntimeError(f"port {port} on {HOST} is in use; is another run going?")
        env = {k: v for k, v in os.environ.items() if not k.lower().endswith("_proxy")}
        media_log, log = self.folder / "livekit.log", self.folder / "server.log"
        log.unlink(missing_ok=True)
        media = spawn([self.livekit_bin, "--config", "livekit.yaml"], env, media_log, cwd=self.folder)
        chat = spawn([self.server_bin], env, log, cwd=self.folder)
        self.procs = [media, chat]
        for proc, port, out in ((media, PORT + 1000, media_log), (chat, PORT, log)):
            wait_for(f"port {port}", lambda: proc.poll() is None and listening(port), 30, out)

    def stop(self):
        for proc in reversed(self.procs):
            stop(proc)
        self.procs = []

    def setup_token(self):
        log = self.folder / "server.log"
        found = wait_for(
            "the setup token",
            lambda: re.search(r"Setup token\s+(\S+)", log.read_text(errors="replace")),
            20, log,
        )
        return found.group(1)


def fingerprint(server_bin):
    digest = hashlib.sha256()
    scripts = (HERE / name for name in ("seed.py", "api.py", "server.py"))
    for path in (Path(server_bin), *scripts, *sorted(HERE.glob("*.mp4"))):
        digest.update(path.read_bytes())
    return digest.hexdigest()[:16]


def as_people(password):
    """The environment of the scripts that act as the server's people."""
    return dict(os.environ, SIDE_BY_SIDE_HOST=f"{HOST}:{PORT}", SIDE_BY_SIDE_PASSWORD=password)


def seeded(cache, server_bin, livekit_bin, fresh=False):
    """A folder holding a filled server and seed.json (the password)."""
    target = Path(cache) / f"seed-{fingerprint(server_bin)}"
    done = target / "seed.json"
    if not fresh and done.exists() and time.time() - done.stat().st_mtime < KEEP_SECONDS:
        return target
    print("filling a new test server ...", flush=True)
    for old in Path(cache).glob("seed-*"):
        shutil.rmtree(old)
    write_config(target, secrets.token_hex(24))
    password = secrets.token_urlsafe(12) + "-7Aa!"
    server = Server(target, server_bin, livekit_bin)
    server.start()
    try:
        subprocess.run(
            [sys.executable, str(HERE / "seed.py"), server.setup_token()],
            cwd=target, check=True, timeout=600, env=as_people(password),
        )
    finally:
        server.stop()
    done.write_text(json.dumps({"password": password}))
    return target


class Others:
    """The people a scene needs to do something while the client shows it."""

    def __init__(self, folder, password):
        self.proc = subprocess.Popen(
            [sys.executable, str(HERE / "others.py")], cwd=folder, env=as_people(password),
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True,
        )

    def do(self, *words):
        self.proc.stdin.write(json.dumps(words) + "\n")
        self.proc.stdin.flush()
        answer = self.proc.stdout.readline().strip()
        if answer != "done":
            raise RuntimeError(f"others {' '.join(words)}: {answer or 'stopped'}")

    def stop(self):
        self.proc.kill()
        self.proc.wait(10)


def copy_of(source, folder):
    shutil.rmtree(folder, ignore_errors=True)
    shutil.copytree(source, folder, ignore=shutil.ignore_patterns("*.log", "seed.json"))
    return folder
