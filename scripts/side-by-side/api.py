"""Talks to the test server as its other people do. Run in the server's folder,
with the password of every account in SIDE_BY_SIDE_PASSWORD (server.py does
both)."""

import asyncio
import json
import os
import ssl
import time
import uuid

import requests
import websockets

HOST = os.environ["SIDE_BY_SIDE_HOST"]
BASE = f"https://{HOST}"
PASSWORD = os.environ["SIDE_BY_SIDE_PASSWORD"]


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


def sign_in(name):
    """A new token for `name`."""
    return call("POST", "/api/v1/auth/login",
                json={"username": name, "password": PASSWORD})["token"]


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
