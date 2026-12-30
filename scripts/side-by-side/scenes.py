"""The screens the two clients are compared on, in the order they are walked.

A scene is the steps that reach it from #general, and a text that must then
be on screen: without it the picture is marked, not trusted. Steps are shared
unless a client needs its own (`rust=`). Steps that name a text work wherever
a client puts it; a step with coordinates is for icons, which have none.

  ("key", "ctrl+k", ...)   keys, as xdotool names them
  ("type", text)
  ("on", text[, area])     click the text      ("ron", ...) right-click it
  ("=on", ...)             the same, minding capitals
  ("click", x, y)          ("rclick", x, y); a negative x or y counts from the
                           right or the bottom edge
  ("wheel", x, y, n)       n notches down, negative is up
  ("see", text[, area])    wait for the text
  ("others", what, ...)    other people do something in a call (others.py)
"""

from dataclasses import dataclass

from desk import HEIGHT, WIDTH

LEFT = (0, 0, 240, HEIGHT)
RIGHT = (WIDTH - 220, 0, WIDTH, HEIGHT)
TOP = (0, 0, WIDTH, 130)
BOTTOM = (0, HEIGHT - 70, WIDTH, HEIGHT)
# Small text in a corner reads only in a small area.
CORNER = (WIDTH - 200, HEIGHT - 40, WIDTH, HEIGHT)


@dataclass(frozen=True)
class Scene:
    name: str
    steps: tuple = ()
    see: str = ""
    rust: tuple = None
    rust_see: str = None
    after: tuple = ()
    rust_after: tuple = ()

    def steps_for(self, client):
        return self.rust if client == "rust" and self.rust is not None else self.steps

    def see_for(self, client):
        return self.rust_see if client == "rust" and self.rust_see is not None else self.see


def go(channel):
    """Jump to a channel with the quick switcher."""
    return (("key", "ctrl+k"), ("type", channel), ("key", "Return"))


def settings(name, page, see, rust_see=None):
    steps = (("key", "ctrl+comma"), ("see", "Privacy"), ("=on", page))
    return Scene(f"settings-{name}", steps, see, rust_see=rust_see)


CALL = (("=on", "General", LEFT), ("see", "Secured"), ("=on", "General", LEFT))
CHAT = (("others", "leave"),)

SCENES = (
    Scene("main", see="general"),
    Scene("messages-up", (("wheel", 640, 400, -6),), "general"),
    Scene("messages-top", (("wheel", 640, 400, -14),), "Release plan"),
    Scene("files", (("wheel", 640, 400, -5),), "notes.txt"),
    Scene("message-menu", (("ron", "Newest line 4"),), "Reply"),
    Scene("plus-menu", (("click", 314, 708),), "Upload"),
    Scene("emoji", (("key", "ctrl+e"),), "Search"),
    Scene("switcher", (("key", "ctrl+k"),), "general"),
    Scene("pins", (("click", 936, 101),), "Pinned"),
    Scene("threads", (("click", 967, 101),), "Release plan talk"),
    Scene("media", (("click", 999, 101),), "Media"),
    Scene("member-profile", (("on", "bob", RIGHT),), "Message"),
    Scene("member-menu", (("ron", "bob", RIGHT),), "Profile"),
    Scene("status-menu", (("on", "Online", BOTTOM),), "Invisible"),
    Scene("server-menu", (("click", 223, 89),), "Notification"),
    Scene("channel-menu", (("ron", "random", LEFT),), "Mute"),
    Scene("direct", (("on", "Direct", CORNER),), "Requests"),
    Scene("requests", (("on", "Direct", CORNER), ("on", "Requests")), "Block"),
    Scene("dm", (("on", "Direct", CORNER), ("on", "Chats"), ("on", "Hi Alice")), "number 3"),
    Scene("dm-main", go("bob"), "number 3",
          rust=(("on", "Direct", CORNER), ("on", "Chats"), ("on", "Hi Alice"),
                ("click", 1070, 302))),
    Scene("moderation", (("click", 249, 89),), "Reports"),
    Scene("moderation-report", (("click", 249, 89), ("on", "reported for")), "Review"),
    Scene("create-channel", (("click", 223, 89), ("on", "Create Channel")), "Cancel"),
    Scene("create-category", (("click", 223, 89), ("on", "Create Category")), "Cancel"),
    Scene("edit-channel", (("ron", "random", LEFT), ("on", "Edit Channel")), "Cancel"),
    Scene("delete-channel", (("ron", "random", LEFT), ("on", "Delete Channel")), "Cancel"),
    Scene("purge", (("ron", "random", LEFT), ("on", "Purge Messages")), "Confirm Purge",
          rust_see="Cancel"),
    Scene("announcements", go("announcements"), "announcements"),
    Scene("forum", go("ideas"), "Crash on start"),
    Scene("forum-new-post", go("ideas") + (("click", 1198, 147),), "Cancel",
          rust=go("ideas") + (("on", "New Post"),)),
    # The current client's controls come from the system's web view: on Windows
    # they are Chromium's, which this client's are drawn after.
    Scene("video", (*go("pictures"), ("wheel", 640, 400, 20)), "Sunset clip"),
    settings("account", "Account", "Password"),
    settings("privacy", "Privacy", "Direct messages"),
    settings("uploads", "My uploads", "uploads"),
    settings("appearance", "Appearance", "Theme"),
    settings("accessibility", "Accessibility", "motion"),
    settings("voice", "Voice", "Input"),
    settings("text-images", "Text", "link"),
    settings("notifications", "Notifications", "sound"),
    settings("keybinds", "Keybinds", "Push"),
    settings("streamer", "Streamer mode", "Streamer"),
    settings("advanced", "Advanced", "Developer"),
    settings("diagnostics", "Diagnostics", "log"),
    settings("about", "About", "Version"),
    # The Rust client keeps the results open until they are closed.
    Scene("search", (("key", "ctrl+f"), ("type", "pizza"), ("key", "Return")), "pizza",
          rust_after=(("click", 1240, 98),)),
    Scene("ring", (("others", "ring", "bob"),), "Accept", after=(("others", "leave"),)),
    # The conversation in the main pane.
    Scene("dm-ring", (("others", "ring", "bob"), *go("bob")), "Join with video", after=CHAT),
    Scene("dm-live", (("others", "join", "alice", "bob"), *go("bob")), "Call in progress"),
    # The Join of the line in the chat: that of the panel reads badly.
    Scene("dm-call", (*go("bob"), ("=on", "Join", (300, 330, 900, 660))), "Secured", after=CHAT),
    Scene("dm-call-alone", go("bob"), "left the call"),
    # Last: the call stays up until the client is closed.
    Scene("voice", (("=on", "General", LEFT),), "Secured"),
    # The second click on the channel of the call opens it.
    Scene("call-alone", CALL, "Pop out call", after=CHAT),
    Scene("call-people", (("others", "join", "General", "bob", "carol", "dave"), *CALL), "Pop out call",
          after=CHAT),
    Scene("call-video", (("others", "join", "General", "bob", "carol", "dave"), ("others", "camera", "bob"),
                         ("others", "screen", "carol"), *CALL), "Pop out call", after=CHAT),
)

# Seen on the way in; they cannot be reached again once signed in.
BEFORE_SIGN_IN = ("signin", "certificate")
NAMES = BEFORE_SIGN_IN + tuple(scene.name for scene in SCENES)


def pick(wanted):
    """The names asked for, in walking order. A name may be a start of one."""
    if not wanted:
        return NAMES
    picked = set()
    for want in wanted:
        hits = [n for n in NAMES if n == want] or [n for n in NAMES if n.startswith(want)]
        if not hits:
            raise SystemExit(f"no scene called {want!r}; --list shows them")
        picked.update(hits)
    return tuple(n for n in NAMES if n in picked)
