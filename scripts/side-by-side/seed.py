"""Fills a fresh OwnCord server with the content the scenes show: people and
roles, channels of every kind, messages, files, a poll, a thread, pins, forum
posts, direct messages and reports.

usage: seed.py <host:port> <setup_token>, in the server's folder, with the
password for every account in SIDE_BY_SIDE_PASSWORD (server.py does both)."""

import asyncio
import io
import json
import math
import os
import ssl
import struct
import sys
import time
import uuid
import wave
from pathlib import Path

import requests
import websockets
from PIL import Image, ImageDraw

HERE = Path(__file__).resolve().parent

HOST, TOKEN = sys.argv[1], sys.argv[2]
BASE = f"https://{HOST}"
PASSWORD = os.environ["SIDE_BY_SIDE_PASSWORD"]

PEOPLE = {
    "alice": "Alice Cooper", "bob": "Bob", "carol": "Carolina Wilhelmina van den Bergh",
    "dave": "dave", "eve": "Eve", "frank": "Frank the Tank 🚜", "grace": "Grace",
    "heidi": "Heidi", "ivan": "Иван", "judy": "ジュディ", "mallory": "Mallory",
    "oscar": "Oscar",
}
TALKERS = ("owner", "alice", "bob", "carol", "dave", "eve", "frank", "judy", "ivan")
ROLES = (
    ("Event Team With A Long Name", "#e67e22", 30, True),
    ("Gamers", "#9b59b6", 25, False),
    ("Pale yellow", "#ffffcc", 24, True),
)
LONG_NAME = "rules-and-a-very-long-channel-name-that-does-not-fit"


class Pinned(requests.adapters.HTTPAdapter):
    # The server's own certificate is the only one trusted, so its name is not checked.
    def init_poolmanager(self, *args, **kwargs):
        super().init_poolmanager(*args, assert_hostname=False, **kwargs)


HTTP = requests.Session()
HTTP.trust_env = False
HTTP.verify = "data/cert.pem"
HTTP.mount(BASE, Pinned())


def call(method, path, token=None, required=True, **kwargs):
    headers = {"Authorization": "Bearer " + token} if token else {}
    for _ in range(8):
        reply = HTTP.request(method, BASE + path, headers=headers, **kwargs)
        if reply.status_code != 429:
            break
        time.sleep(float(reply.headers.get("Retry-After", "2")) + 0.2)
    if required and reply.status_code >= 300:
        raise RuntimeError(f"{method} {path}: {reply.status_code} {reply.text[:200]}")
    try:
        return reply.json()
    except ValueError:
        return {}


def picture(width, height, colour, text="", kind="PNG"):
    image = Image.new("RGB", (width, height), colour)
    draw = ImageDraw.Draw(image)
    for x in range(0, width, max(20, width // 12)):
        draw.line((x, 0, width - x, height), fill=(255, 255, 255), width=2)
    draw.text((10, 10), text, fill=(0, 0, 0))
    data = io.BytesIO()
    image.save(data, kind)
    return data.getvalue()


def moving_picture(width, height):
    frames = [Image.new("RGB", (width, height), (20 * i % 255, 80, 200 - 10 * i)) for i in range(12)]
    for i, frame in enumerate(frames):
        ImageDraw.Draw(frame).ellipse((i * 8, i * 5, i * 8 + 40, i * 5 + 40), fill=(255, 200, 0))
    data = io.BytesIO()
    frames[0].save(data, "GIF", save_all=True, append_images=frames[1:], duration=80, loop=0)
    return data.getvalue()


def sound(seconds):
    data = io.BytesIO()
    with wave.open(data, "wb") as out:
        out.setnchannels(1)
        out.setsampwidth(2)
        out.setframerate(16000)
        out.writeframes(b"".join(
            struct.pack("<h", int(9000 * math.sin(i * 0.15) * abs(math.sin(i / 4000))))
            for i in range(16000 * seconds)
        ))
    return data.getvalue()


def upload(token, name, data, mime):
    return call("POST", "/api/v1/uploads", token, files={"file": (name, data, mime)})["id"]


def accounts():
    """Tokens and user ids of the owner and everyone else."""
    setup = call("POST", "/admin/api/setup", json={
        "setup_token": TOKEN, "username": "owner", "password": PASSWORD,
        "wizard": {"recovery_kit": False},
    })
    tokens = {"owner": setup["token"]}
    invite = call("POST", "/api/v1/invites", tokens["owner"],
                  json={"max_uses": 0, "expires_in_hours": 0})["code"]
    for name in PEOPLE:
        call("POST", "/api/v1/auth/register",
             json={"username": name, "password": PASSWORD, "invite_code": invite})
        tokens[name] = call("POST", "/api/v1/auth/login",
                            json={"username": name, "password": PASSWORD})["token"]
    users = {n: call("GET", "/api/v1/auth/me", t)["id"] for n, t in tokens.items()}
    return tokens, users


def profiles(tokens):
    for name, shown in PEOPLE.items():
        about = f"I am {name}. " + "Long text about me. " * (12 if name == "carol" else 1)
        call("PATCH", "/api/v1/users/me", tokens[name], required=False,
             json={"display_name": shown, "about": about})
    colours = {"alice": (220, 90, 90), "bob": (80, 140, 230), "carol": (90, 190, 120),
               "eve": (200, 120, 220), "judy": (240, 180, 60)}
    for name, colour in colours.items():
        call("POST", "/api/v1/users/me/avatar", tokens[name], required=False,
             files={"file": ("a.png", picture(256, 256, colour, name), "image/png")})


def roles(owner, users):
    made = {}
    for name, colour, position, hoist in ROLES:
        made[name] = call("POST", "/admin/api/roles", owner, json={
            "name": name, "color": colour, "position": position, "hoist": hoist,
            "mentionable": True, "permissions": 0,
        })["id"]
    for user, role in (("carol", ROLES[0][0]), ("dave", "Gamers"), ("eve", "Pale yellow")):
        call("PUT", f"/admin/api/users/{users[user]}/roles/{made[role]}", owner)
    # Role 3 is the server's own moderator role.
    call("PUT", f"/admin/api/users/{users['alice']}/roles/3", owner)


def channels(owner):
    ids = {}

    def add(name, kind, category, **extra):
        ids[name] = call("POST", "/api/v1/moderation/channels", owner,
                         json={"name": name, "type": kind, "category": category, **extra})["id"]

    for channel in call("GET", "/api/v1/channels", owner):
        ids[channel["name"] + ("-voice" if channel["type"] == "voice" else "")] = channel["id"]
    add("announcements", "announcement", "Information", topic="Only staff writes here")
    add(LONG_NAME, "text", "Information", topic="Read this first. " * 12)
    add("random", "text", "Talk", topic="Anything goes, see https://example.com")
    add("pictures", "text", "Talk")
    add("empty-room", "text", "Talk")
    add("slow", "text", "Talk", slow_mode=30)
    add("adults", "text", "Talk", nsfw=True)
    add("ideas", "forum", "Talk", topic="Post your ideas")
    for number in range(1, 15):
        add(f"project-{number:02}", "text", "Projects")
    add("Lounge", "voice", "Rooms")
    add("Gaming with friends", "voice", "Rooms", voice_max_users=4)
    add("Locked room", "voice", "Rooms", password="secret")
    add("New room", "voice", "Rooms")
    call("PUT", f"/api/v1/moderation/channels/{ids['New room']}/join-to-create", owner,
         required=False, json={"enabled": True})
    call("PUT", f"/admin/api/channels/{ids['announcements']}/permissions/4", owner,
         required=False, json={"allow": 0, "deny": 1})
    return ids


def forum_tags(owner, forum):
    call("PATCH", f"/api/v1/moderation/channels/{forum}", owner,
         json={"guidelines": "Be kind. One idea per post."})
    reply = call("PUT", f"/api/v1/moderation/channels/{forum}/forum", owner, json={
        "require_tag": False, "default_auto_archive_minutes": 4320,
        "tags": [{"name": "Bug", "emoji": "🐛"}, {"name": "Idea", "emoji": "💡"},
                 {"name": "Done", "emoji": ""}],
    })
    return [tag["id"] for tag in reply.get("available_tags") or reply.get("tags") or []]


def extras(owner, general):
    """Custom emoji, stickers and a webhook."""
    for code, colour in (("party", (255, 80, 160)), ("blob", (80, 200, 255)),
                         ("verylongshortcode_for_an_emoji01", (120, 120, 120))):
        call("POST", "/api/v1/emoji", owner, data={"shortcode": code},
             files={"file": ("e.png", picture(64, 64, colour), "image/png")})
    call("POST", "/api/v1/emoji", owner, data={"shortcode": "spin"},
         files={"file": ("e.gif", moving_picture(64, 64), "image/gif")})
    for name, colour in (("hello", (250, 200, 60)), ("thanks", (60, 200, 120))):
        call("POST", "/api/v1/stickers", owner, data={"name": name, "related_emoji": "👋"},
             files={"file": ("s.png", picture(320, 320, colour, name), "image/png")})
    return call("POST", "/admin/api/webhooks", owner,
                json={"channel_id": general, "name": "GitHub"})


def message_id():
    return f"{int(time.time() * 1000)}:{uuid.uuid4()}"


class Socket:
    async def open(self, token):
        context = ssl.create_default_context(cafile="data/cert.pem")
        context.check_hostname = False
        self.socket = await websockets.connect(
            f"wss://{HOST}/api/v1/ws", ssl=context, max_size=None, origin=BASE)
        await self.socket.send(json.dumps({"type": "auth", "payload": {
            "token": token, "last_seq": 0, "epoch": 2, "features": ["voice_roster"]}}))
        self.waiting = {}
        self.reader = asyncio.create_task(self._read())
        return self

    async def _read(self):
        try:
            async for raw in self.socket:
                frame = json.loads(raw)
                future = self.waiting.get(frame.get("id"))
                if future and not future.done():
                    future.set_result(frame)
        except websockets.ConnectionClosed:
            return

    async def ask(self, kind, payload):
        for _ in range(12):
            key = str(uuid.uuid4())
            future = self.waiting[key] = asyncio.get_running_loop().create_future()
            await self.socket.send(json.dumps({"type": kind, "id": key, "payload": payload}))
            reply = await asyncio.wait_for(future, 10)
            if reply["type"] != "error":
                await asyncio.sleep(0.13)
                return reply["payload"]
            if reply["payload"].get("code") not in ("RATE_LIMITED", "SLOW_MODE"):
                raise RuntimeError(f"{kind}: {reply['payload']}")
            await asyncio.sleep(min(float(reply["payload"].get("retry_after") or 1) + 0.1, 8))
        raise RuntimeError(f"{kind}: still rate limited")

    async def say(self, channel, text, reply=None, files=()):
        payload = await self.ask("chat_send", {
            "channel_id": channel, "content": text, "reply_to": reply,
            "attachments": list(files), "client_message_id": message_id()})
        return payload.get("message_id") or payload.get("id")

    async def tell(self, kind, payload):
        await self.socket.send(json.dumps({"type": kind, "id": str(uuid.uuid4()), "payload": payload}))
        await asyncio.sleep(0.25)


async def general_chat(ws, channel_ids, users, tokens):
    """The messages of #general, oldest first. Returns two worth pinning."""
    general = channel_ids["general"]
    for i in range(24):
        who = ("alice", "bob", "carol", "dave")[i // 3 % 4]
        line = f"History line {i}: the quick brown fox jumps over the lazy dog. "
        await ws[who].say(general, line * (1 + i % 3))
    plan = await ws["alice"].say(general, (
        "# Release plan\n**Bold**, *italic*, ~~strike~~, `inline code` and ||a hidden spoiler||\n"
        "> a quote\n- one\n- two\n  - nested\n1. first\n2. second"))
    await ws["bob"].say(general, "Looks good to me", reply=plan)
    await ws["carol"].say(general, (
        "```rust\nfn main() {\n    println!(\"a code block with a very long line that has to scroll "
        "sideways because it does not fit in the chat column at all\");\n}\n```"))
    await ws["dave"].say(general, (
        f"Hey <@{users['alice']}> and @everyone, look at <#{channel_ids['random']}> "
        ":party: :spin: 🎉"))
    await ws["dave"].say(general, "🎉🎉🎉")
    await ws["dave"].say(general, ":party: :blob:")
    await ws["eve"].say(general, (
        "Link: https://github.com/J3vb/OwnCord and a [named link](https://example.com/some/path) "
        "<t:1798099200:R>"))
    long = await ws["frank"].say(general, "Averyveryverylongwordwithoutanyspaces" * 9)
    await files(ws, channel_ids, tokens)
    return plan, long


CODE = b"""# Says hello to everyone in a list.
import sys

def greet(names, polite=True):
    for number, name in enumerate(names, 1):
        word = "Hello" if polite else "Hey"
        print(f"{number}. {word}, {name}!")

if __name__ == "__main__":
    greet(sys.argv[1:] or ["alice", "bob"])
"""


async def files(ws, channel_ids, tokens):
    general, pictures = channel_ids["general"], channel_ids["pictures"]
    sizes = (((1600, 900), (90, 130, 190)), ((600, 1400), (190, 90, 120)),
             ((900, 900), (90, 190, 120)))
    photos = [upload(tokens["alice"], f"photo-{i}.png", picture(*size, colour, f"photo {i}"), "image/png")
              for i, (size, colour) in enumerate(sizes)]
    await ws["alice"].say(general, "Three pictures", files=photos)
    wide = upload(tokens["alice"], "wide.png", picture(2400, 500, (120, 90, 60), "wide"), "image/png")
    await ws["alice"].say(pictures, "One wide", files=[wide])
    await ws["bob"].say(pictures, "A tiny one and a gif", files=[
        upload(tokens["bob"], "tiny.png", picture(24, 24, (0, 90, 60)), "image/png"),
        upload(tokens["bob"], "move.gif", moving_picture(240, 160), "image/gif")])
    for who, text, name in (("dave", "Held upright", "upright.mp4"), ("carol", "Sunset clip", "clip.mp4")):
        video = upload(tokens[who], name, (HERE / name).read_bytes(), "video/mp4")
        await ws[who].say(pictures, text, files=[video])
    long_name = "report-with-a-very-long-file-name-that-will-not-fit-on-one-line-2026-final-v2.pdf"
    await ws["bob"].say(general, "Files", files=[
        upload(tokens["bob"], long_name, b"%PDF-1.4 test" * 900, "application/pdf"),
        upload(tokens["bob"], "notes.txt", b"hello\n" * 50, "text/plain"),
        upload(tokens["bob"], "greet.py", CODE, "text/plain"),
        upload(tokens["bob"], "sound.wav", sound(6), "audio/wav")])


async def poll_and_thread(ws, general, plan):
    await ws["carol"].ask("poll_create", {
        "client_message_id": message_id(), "channel_id": general,
        "question": "Where do we eat on Friday evening?", "duration_hours": 24,
        "allow_multiselect": False,
        "answers": [{"text": "Pizza", "emoji": "🍕"}, {"text": "Sushi", "emoji": "🍣"},
                    {"text": "The place around the corner with the very long name"}]})
    for user, emoji in (("alice", "👍"), ("bob", "👍"), ("carol", "🎉"), ("dave", "❤️"),
                        ("eve", "👍"), ("frank", ":party:")):
        await ws[user].tell("reaction_add", {"message_id": plan, "emoji": emoji})
    made = await ws["bob"].ask("thread_create", {
        "channel_id": general, "message_id": plan, "name": "Release plan talk",
        "auto_archive_minutes": 1440})
    thread = (made.get("thread") or {}).get("id") or made.get("thread_id") or made.get("id")
    for i in range(8):
        await ws[("alice", "bob")[i % 2]].say(thread, f"Thread reply {i}")


async def other_channels(ws, channel_ids, tags, tokens):
    for name in ("random", "announcements", "project-01", "project-02", "adults", "slow", LONG_NAME):
        for i in range(5):
            await ws["owner"].say(channel_ids[name], f"{name} message {i}")
    posts = (("alice", "Dark mode for the admin panel"),
             ("bob", "A very long post title that keeps going on and on until it no longer fits"),
             ("carol", "Crash on start"), ("dave", "Short"))
    for i, (user, title) in enumerate(posts):
        attached = []
        if i == 2:
            shot = picture(800, 600, (40, 40, 90), "shot")
            attached = [upload(tokens[user], "shot.png", shot, "image/png")]
        await ws[user].ask("forum_post_create", {
            "client_message_id": message_id(), "channel_id": channel_ids["ideas"], "name": title,
            "content": f"Opening message of {title}. " * 4, "attachments": attached,
            "tag_ids": tags[i % 3:i % 3 + 1]})


def accept(token, sender):
    """One conversation in the chat list; the others stay message requests."""
    for request in call("GET", "/api/v1/dm-requests/", token)["requests"]:
        if request["sender"]["id"] == sender:
            call("POST", f"/api/v1/dm-requests/{request['id']}/accept", token, json={})


async def direct_messages(ws, users, tokens):
    for user in ("bob", "carol", "eve", "judy"):
        chat = call("POST", "/api/v1/dms", tokens[user], json={"recipient_id": users["alice"]})
        channel = chat.get("channel_id") or chat.get("id")
        for i in range(4):
            await ws[user].say(channel, f"Hi Alice, this is {user}, number {i}")
    accept(tokens["alice"], users["bob"])
    group = call("POST", "/api/v1/dms/group", tokens["bob"], json={
        "recipient_ids": [users[u] for u in ("alice", "carol", "dave", "eve")],
        "name": "Weekend trip"})
    channel = group.get("channel_id") or group.get("id")
    await ws["bob"].say(channel, "Who drives?")
    await ws["carol"].say(channel, "I can")


def review_sign_ins(token):
    """Without this both apps warn about the sign-ins made while filling.
    Listing the sessions marks all but the caller's own as seen, so two list."""
    other = call("POST", "/api/v1/auth/login",
                 json={"username": "alice", "password": PASSWORD})["token"]
    call("GET", "/api/v1/users/me/sessions", other)
    call("GET", "/api/v1/users/me/sessions", token)


def reports(tokens, users, message):
    for i, reporter in enumerate(("bob", "carol", "eve")):
        call("POST", "/api/v1/reports", tokens[reporter], json={
            "target_type": "user" if i else "message",
            "target_id": str(users["mallory"] if i else message),
            "reason": ("spam", "harassment", "other")[i],
            "detail": "Please look at this. " * (i * 6 + 1)})


async def last_messages(ws, general, hook):
    path = hook["url_path"]
    call("POST", path, json={"content": "Build **#42** passed on `main`", "username": "CI bot"})
    call("POST", path, json={"embeds": [{"title": "New release", "description": "3.1.0 is out",
                                         "url": "https://example.com"}]})
    await ws["bob"].tell("presence_update", {
        "status": "idle", "custom_status": "Away for lunch, back in a while"})
    await ws["carol"].tell("presence_update", {"status": "dnd"})
    for i in range(6):
        await ws["bob"].say(general, f"Newest line {i}")


async def fill():
    tokens, users = accounts()
    profiles(tokens)
    owner = tokens["owner"]
    roles(owner, users)
    ids = channels(owner)
    tags = forum_tags(owner, ids["ideas"])
    hook = extras(owner, ids["general"])
    ws = {name: await Socket().open(tokens[name]) for name in TALKERS}
    await asyncio.sleep(1)
    plan, long = await general_chat(ws, ids, users, tokens)
    await poll_and_thread(ws, ids["general"], plan)
    for message in (plan, long):
        call("POST", f"/api/v1/channels/{ids['general']}/pins/{message}", owner)
    await other_channels(ws, ids, tags, tokens)
    await direct_messages(ws, users, tokens)
    reports(tokens, users, long)
    await last_messages(ws, ids["general"], hook)
    review_sign_ins(tokens["alice"])
    for socket in ws.values():
        await socket.socket.close()


asyncio.run(fill())
