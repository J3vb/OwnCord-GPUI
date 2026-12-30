"""Other people in a call, for the scenes: reads one JSON list per line and
answers "done", or what went wrong.

  ["join", channel, name, ...]   into the voice channel; "alice" for the
                                 conversation of the one person with alice
  ["ring", name]                 joins that conversation and rings alice there
  ["camera", name]  ["screen", name]
  ["leave"]                      everybody

They send no sound and no picture, so a client shows who is there and what
waits, not what a video looks like."""

import asyncio
import json
import sys

import api


class People:
    def __init__(self):
        self.sockets = {}
        self.tokens = {}
        self.inside = set()

    async def socket(self, name):
        if name not in self.sockets:
            self.tokens[name] = api.sign_in(name)
            self.sockets[name] = await api.Socket().open(self.tokens[name])
            await asyncio.sleep(0.5)
        return self.sockets[name]

    def channel(self, name, where):
        token = self.tokens[name]
        if where == "alice":
            alice = api.call("GET", "/api/v1/auth/me", api.sign_in("alice"))["id"]
            chat = api.call("POST", "/api/v1/dms", token, json={"recipient_id": alice})
            return chat.get("channel_id") or chat["id"]
        for channel in api.call("GET", "/api/v1/channels", token):
            if channel["name"] == where and channel["type"] == "voice":
                return channel["id"]
        raise RuntimeError(f"no voice channel {where}")

    async def join(self, where, *names):
        for name in names:
            socket = await self.socket(name)
            channel = self.channel(name, where)
            await socket.tell("voice_join", {"channel_id": channel, "user_initiated": True})
            self.inside.add(name)
        return channel

    async def ring(self, name):
        channel = await self.join("alice", name)
        await asyncio.sleep(0.5)
        await self.sockets[name].tell("call_ring", {"channel_id": channel})

    async def camera(self, name):
        await self.sockets[name].tell("voice_camera", {"enabled": True})

    async def screen(self, name):
        await self.sockets[name].tell("voice_screenshare", {"enabled": True})

    async def leave(self):
        for name in self.inside:
            await self.sockets[name].tell("voice_leave", {})
        self.inside.clear()


async def main():
    people = People()
    does = {f.__name__: f for f in
            (people.join, people.ring, people.camera, people.screen, people.leave)}
    lines = asyncio.StreamReader()
    await asyncio.get_running_loop().connect_read_pipe(
        lambda: asyncio.StreamReaderProtocol(lines), sys.stdin)
    while line := await lines.readline():
        what, *rest = json.loads(line)
        try:
            await does[what](*rest)
            print("done", flush=True)
        except Exception as error:  # the run goes on without this scene
            print(f"{type(error).__name__}: {error}".replace("\n", " "), flush=True)


asyncio.run(main())
