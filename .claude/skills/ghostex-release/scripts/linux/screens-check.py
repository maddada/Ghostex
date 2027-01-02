#!/usr/bin/env python3
"""Do Ghostex's windows stay in sight with several screens? Runs a built Linux app on Hyprland and KDE.

  screens-check.py <app> [--layout <name>]... [--out <folder>] [--fresh]

<app> is a release's .tar.zst, or a folder: a local build (apps/desktop/build/linux/Ghostex) or an unpacked package.
Every layout runs in a hidden desktop of its own, several at the same time, with a made-up profile and a
stand-in for Claude: nothing is shown on your screen, and your own Ghostex, home folder and logins are not
visible to it. In each one the check opens a Live page, Settings and a session's own window (its popup),
leaves them on the other screen, opens them again, starts Ghostex anew and opens them once more. It drags
Floating Capture's button there, leaves Capture's prompt box and picture editor and the main window there,
and takes a picture of an area. It fails when a window ends up out of sight, somewhere else than it was left, or
at another size, and when an area picture has no way out or comes out wrong.

  --layout  only this one (repeat for more): LAYOUTS
  --out     where the pictures, logs and result.json go (default: a new folder in /tmp)
  --fresh   download the web engine again instead of using the one from an earlier run

Needs Hyprland, sway, foot, Xwayland, bwrap, pasta, grim, cc and a graphics card with 2 GB free. When KDE's window
manager isn't installed, its packages are fetched from Arch's servers and unpacked in ~/.cache/ghostex-screens-check;
nothing gets installed. Run it through the queue:
  tooling/test-slot app python3 .claude/skills/ghostex-release/scripts/linux/screens-check.py <app>
Exits 1 when Ghostex failed a check or crashed, 2 when a room or the whole check could not run to its end.
"""

import concurrent.futures
import contextlib
import ctypes
import fcntl
import glob
import hashlib
import json
import os
import re
import shutil
import socket
import struct
import subprocess
import sys
import tempfile
import threading
import time
import uuid
import zlib

# Screens in the order they are connected: name, x, y, width, height, scale. Hyprland tells X11 apps, which
# Ghostex is, that they stand in one row in that order, wherever they really are (GitHub issue #3243).
# `main` holds the main window; the windows are left on `other`.
LAYOUTS = {
    "stacked": {
        "screens": [("A", 0, 0, 2560, 1440, 1), ("B", 0, 1440, 2560, 1440, 1)],
        "main": "B", "other": "A",
    },
    "right-one-first": {
        "screens": [("B", 2560, 0, 2560, 1440, 1), ("A", 0, 0, 2560, 1440, 1)],
        "main": "B", "other": "A",
    },
    "screen-gone": {
        "screens": [("A", 0, 0, 2560, 1440, 1), ("B", 2560, 0, 2560, 1440, 1)],
        "main": "B", "other": "A", "unplug": True,
    },
    "scaled-above": {
        "screens": [("A", 0, 0, 3840, 2160, 1.5), ("B", 0, 1440, 2560, 1440, 1)],
        "main": "B", "other": "A",
    },
    "scaled-main": {
        "screens": [("B", 0, 0, 3840, 2160, 1.5), ("A", 2560, 0, 2560, 1440, 1)],
        "main": "B", "other": "A",
    },
    "screen-later": {
        "screens": [("B", 0, 0, 2560, 1440, 1)], "later": ("A", 2560, 0, 2560, 1440, 1),
        "main": "B", "other": "A",
    },
    "kde-stacked": {
        "screens": [("A", 0, 0, 2560, 1440, 1), ("B", 0, 1440, 2560, 1440, 1)],
        "main": "B", "other": "A", "kde": True,
    },
    "kde-screen-gone": {
        "screens": [("A", 0, 0, 2560, 1440, 1), ("B", 0, 1440, 2560, 1440, 1)],
        "main": "B", "other": "A", "kde": True, "unplug": True,
    },
}
ONE_SCREEN = {"screens": [("B", 0, 0, 2560, 1440, 1)], "main": "B", "other": None}
PAGE_TITLE = "Garden plan"
CHAT_TITLES = ("Show me the plan", "Claude Session")
# Up to 15.0.2 it had none.
BUTTON_TITLES = ("Ghostex Capture", "")
BUTTON_SIZE = lambda width, height: 30 <= width <= 170 and 30 <= height <= 100
# A hand starts gently: one jump out of a window's narrow top edge doesn't drag the window.
DRAG_STEPS = [0.0025] * 4 + [0.0495] * 20
REAL_SERVER_PORT = 58744
# Megabytes of the graphics card. Ten rooms at once once filled a card of 8 GB that the user's desktop was on.
ROOM_NEEDS, LEFT_FREE = 1000, 1000
# The same of the computer's memory, and never more rooms than this at once.
ROOM_NEEDS_MAIN, LEFT_FREE_MAIN, MOST_ROOMS = 2000, 8000, 2
NO_GRAPHICS_MEMORY = "No GPU adapter found"
AGENTS = ("claude", "codex", "copilot", "opencode", "gemini", "cursor-agent", "amp", "droid", "grok", "hermes", "pi", "kiro-cli")
CACHE = os.path.expanduser("~/.cache/ghostex-screens-check")
STATE = os.path.expanduser("~/.local/state/ghostex")


# ---------------------------------------------------------------------------------------------------
# The stand-in for Claude Code: answers every message with a Live page that asks something.


def stand_in_claude():
    args = sys.argv[1:]
    if "--version" in args or "-v" in args:
        return print("2.1.330 (Claude Code)")
    if args[:2] == ["auth", "status"]:
        return print(json.dumps({"loggedIn": True, "authMethod": "claude.ai", "apiProvider": "firstParty",
                                 "email": "baker@example.com", "subscriptionType": "max"}))
    if "stream-json" not in args:
        time.sleep(3600)
        return None
    session = next((args[args.index(flag) + 1] for flag in ("--resume", "--session-id") if flag in args), str(uuid.uuid4()))
    transcript = os.path.expanduser("~/.claude/projects/" + re.sub(r"[^A-Za-z0-9]", "-", os.getcwd()))
    os.makedirs(transcript, exist_ok=True)
    lock, last = threading.Lock(), [None]

    def out(message):
        with lock:
            print(json.dumps({"session_id": session, "uuid": str(uuid.uuid4()), **message}), flush=True)

    def write(kind, message):
        """A line of the transcript, which Ghostex reads the chat from."""
        line = {"parentUuid": last[0], "isSidechain": False, "userType": "external", "cwd": os.getcwd(), "sessionId": session,
                "version": "2.1.330", "type": kind, "message": message, "uuid": str(uuid.uuid4()),
                "timestamp": time.strftime("%Y-%m-%dT%H:%M:%S.000Z", time.gmtime())}
        last[0] = line["uuid"]
        with open(f"{transcript}/{session}.jsonl", "a") as file:
            file.write(json.dumps(line) + "\n")

    def answer(asked):
        out({"type": "system", "subtype": "init", "cwd": os.getcwd(), "model": "claude-opus-5-6", "tools": [],
             "mcp_servers": [], "permissionMode": "default", "slash_commands": [], "apiKeySource": "none"})
        write("user", {"role": "user", "content": asked})
        spec = {"title": PAGE_TITLE, "summary": "Three beds and one path.",
                "sections": [{"heading": "The path", "question": "Which path?", "name": "path",
                              "choices": [{"title": "Gravel"}, {"title": "Flat stones"}]},
                             # A page with one question comes as buttons in the chat and never opens.
                             {"heading": "The beds", "question": "Which bed first?", "name": "bed",
                              "choices": [{"title": "Herbs"}, {"title": "Roses"}]}]}
        folder = tempfile.mkdtemp()
        with open(folder + "/page.json", "w") as file:
            json.dump(spec, file)
        shown = subprocess.run(
            f"cd {folder} && ghostex visual build page.json && ghostex show page.html --allow-broken --reason 'no browser in the test room'",
            shell=True, capture_output=True, text=True, stdin=subprocess.DEVNULL)
        card = re.search(r"```visual\n.*?\n```", shown.stdout, re.S)
        text = "Here is the plan.\n\n" + (card.group(0) if card else shown.stdout + shown.stderr)
        usage = {"input_tokens": 1, "output_tokens": 1}
        said = {"id": "msg_" + uuid.uuid4().hex[:12], "type": "message", "role": "assistant", "model": "claude-opus-5-6",
                "content": [{"type": "text", "text": text}], "stop_reason": "end_turn", "usage": usage}
        write("assistant", said)
        out({"type": "assistant", "parent_tool_use_id": None, "message": said})
        out({"type": "result", "subtype": "success", "is_error": False, "num_turns": 1, "duration_ms": 1, "duration_api_ms": 1,
             "result": "Done.", "total_cost_usd": 0, "usage": usage})

    for line in sys.stdin:
        try:
            message = json.loads(line)
        except ValueError:
            continue
        if message.get("type") == "control_request":
            response = {}
            if message["request"].get("subtype") == "initialize":
                response = {"commands": [], "agents": [], "output_style": "default",
                            "available_output_styles": ["default"],
                            "models": [{"value": "opus", "displayName": "Opus 5.6", "description": ""}],
                            "account": {"email": "baker@example.com", "subscriptionType": "max"}}
            out({"type": "control_response", "response": {"subtype": "success", "response": response,
                                                          "request_id": message["request_id"]}})
        elif message.get("type") == "user":
            content = message["message"]["content"]
            asked = content if isinstance(content, str) else " ".join(part.get("text", "") for part in content)
            threading.Thread(target=answer, args=(asked,), daemon=True).start()
    return None


# ---------------------------------------------------------------------------------------------------
# Inside a hidden desktop.


def run(*command, timeout=20):
    done = subprocess.run(command, capture_output=True, text=True, timeout=timeout, stdin=subprocess.DEVNULL)
    return done.stdout + done.stderr


def wait_for(what, look, seconds):
    end = time.time() + seconds
    while time.time() < end:
        found = look()
        if found:
            return found
        time.sleep(0.1)
    raise RuntimeError(f"{what}: not after {seconds} s")


class X11:
    """The few calls the check needs, on the hidden desktop's X server."""

    def __init__(self):
        self.x, self.test = ctypes.CDLL("libX11.so.6"), ctypes.CDLL("libXtst.so.6")
        self.x.XOpenDisplay.restype = ctypes.c_void_p
        for name in ("XStringToKeysym", "XInternAtom", "XDefaultRootWindow"):
            getattr(self.x, name).restype = ctypes.c_ulong
        # A window that closes while it is asked about must not end the check.
        self.ignore = ctypes.CFUNCTYPE(ctypes.c_int, ctypes.c_void_p, ctypes.c_void_p)(lambda *_: 0)
        self.x.XSetErrorHandler(self.ignore)
        self.display = ctypes.c_void_p(self.x.XOpenDisplay(None))
        self.root = ctypes.c_ulong(self.x.XDefaultRootWindow(self.display))

    def press(self, *keys):
        codes = [self.x.XKeysymToKeycode(self.display, ctypes.c_ulong(self.x.XStringToKeysym(key.encode()))) for key in keys]
        for down, code in [(1, code) for code in codes] + [(0, code) for code in reversed(codes)]:
            self.test.XTestFakeKeyEvent(self.display, code, down, ctypes.c_ulong(0))
        self.x.XSync(self.display, 0)

    def atom(self, name):
        return ctypes.c_ulong(self.x.XInternAtom(self.display, name.encode(), 0))

    def read(self, window, name):
        """A property: a list of numbers, or the text."""
        kind, size, count, left, data = ctypes.c_ulong(), ctypes.c_int(), ctypes.c_ulong(), ctypes.c_ulong(), ctypes.c_void_p()
        self.x.XGetWindowProperty(self.display, window, self.atom(name), ctypes.c_long(0), ctypes.c_long(4096), 0, ctypes.c_ulong(0),
                                  ctypes.byref(kind), ctypes.byref(size), ctypes.byref(count), ctypes.byref(left), ctypes.byref(data))
        if not data.value:
            return []
        if size.value == 32:
            found = list(ctypes.cast(data, ctypes.POINTER(ctypes.c_ulong))[: count.value])
        else:
            found = ctypes.string_at(data, count.value).decode(errors="replace")
        self.x.XFree(data)
        return found

    def look(self, number):
        window, child = ctypes.c_ulong(number), ctypes.c_ulong()
        x, y, width, height, rest = ctypes.c_int(), ctypes.c_int(), ctypes.c_uint(), ctypes.c_uint(), ctypes.c_uint()
        if not self.x.XGetGeometry(self.display, window, ctypes.byref(child), ctypes.byref(x), ctypes.byref(y), ctypes.byref(width),
                                   ctypes.byref(height), ctypes.byref(rest), ctypes.byref(rest)):
            return None
        self.x.XTranslateCoordinates(self.display, window, self.root, 0, 0, ctypes.byref(x), ctypes.byref(y), ctypes.byref(child))
        about = (ctypes.c_int * 40)()
        self.x.XGetWindowAttributes(self.display, window, ctypes.byref(about))
        return {"address": number, "title": self.read(window, "_NET_WM_NAME") or "", "at": [x.value, y.value],
                "size": [width.value, height.value], "pid": (self.read(window, "_NET_WM_PID") or [0])[0], "shown": about[23] == 2}

    def windows(self):
        return [found for found in map(self.look, self.read(self.root, "_NET_CLIENT_LIST")) if found]

    def screens(self):
        """Every screen as x, y, width, height."""

        class Screen(ctypes.Structure):
            _fields_ = [("number", ctypes.c_int), *((side, ctypes.c_short) for side in ("x", "y", "width", "height"))]

        library, count = ctypes.CDLL("libXinerama.so.1"), ctypes.c_int()
        library.XineramaQueryScreens.restype = ctypes.POINTER(Screen)
        found = library.XineramaQueryScreens(self.display, ctypes.byref(count))
        return [(found[at].x, found[at].y, found[at].width, found[at].height) for at in range(count.value)]

    def button(self):
        """Floating Capture's button, which no list of a window manager holds: the one small window that is shown."""
        tops, count, some = ctypes.POINTER(ctypes.c_ulong)(), ctypes.c_uint(), ctypes.c_ulong()
        self.x.XQueryTree(self.display, self.root, ctypes.byref(some), ctypes.byref(some), ctypes.byref(tops), ctypes.byref(count))
        for number in tops[: count.value]:
            window = self.look(number)
            if window and window["shown"] and BUTTON_SIZE(*window["size"]):
                return window
        return None

    def drag(self, start, by):
        """With the left mouse button, in the X server's pixels."""

        def at(share):
            self.test.XTestFakeMotionEvent(self.display, -1, int(start[0] + by[0] * share), int(start[1] + by[1] * share), ctypes.c_ulong(0))
            self.x.XSync(self.display, 0)
            time.sleep(0.03)

        def button(down):
            self.test.XTestFakeButtonEvent(self.display, 1, down, ctypes.c_ulong(0))
            self.x.XSync(self.display, 0)
            time.sleep(0.2)

        at(0)
        time.sleep(0.3)
        button(1)
        for step in range(1, len(DRAG_STEPS) + 1):
            at(sum(DRAG_STEPS[:step]))
        button(0)

    def place(self, number, x, y, width, height):
        self.x.XMoveResizeWindow(self.display, ctypes.c_ulong(number), int(x), int(y), int(width), int(height))
        self.x.XSync(self.display, 0)

    def tell(self, number, name, *data):
        """Asks the window manager for something, as a taskbar does."""
        event = (ctypes.c_long * 24)()
        event[0], event[4], event[5], event[6] = 33, number, self.atom(name).value, 32
        for place, value in enumerate(data):
            event[7 + place] = value
        self.x.XSendEvent(self.display, self.root, 0, ctypes.c_long(0x180000), ctypes.byref(event))
        self.x.XSync(self.display, 0)


class Hand:
    """What a hand works with, made for Hyprland and spoken to over its Wayland socket. X11's test mouse and keys reach the
    windows without Hyprland knowing, which a real mouse and keyboard never do."""

    def __init__(self, *wanted):
        """Asks for Hyprland's makers of these; they become the objects 4, 5 and so on."""
        self.socket = socket.socket(socket.AF_UNIX)
        self.socket.settimeout(10)
        self.socket.connect(os.environ["XDG_RUNTIME_DIR"] + "/" + os.environ["WAYLAND_DISPLAY"])
        self.send(1, 1, struct.pack("<I", 2))  # the list of what there is, as object 2
        self.send(1, 0, struct.pack("<I", 3))  # and a sign that it is complete
        heard, found, complete = b"", {}, False
        while not complete:
            heard += self.socket.recv(65536)
            while len(heard) >= 8 and len(heard) >= (size := struct.unpack_from("<I", heard, 4)[0] >> 16):
                sender, told = struct.unpack_from("<I", heard)[0], heard[8:size]
                if sender == 2:
                    number, length = struct.unpack_from("<II", told)
                    found[told[8 : 7 + length].decode()] = number
                complete = complete or sender == 3
                heard = heard[size:]
        for number, name in enumerate(wanted, 4):
            if name not in found:
                raise RuntimeError(f"Hyprland offers no {name}")
            text = name.encode() + b"\0" * (4 - len(name) % 4)
            self.send(2, 0, struct.pack("<II", found[name], len(name) + 1) + text + struct.pack("<II", 1, number))

    def send(self, number, what, data, files=()):
        socket.send_fds(self.socket, [struct.pack("<II", number, (8 + len(data)) << 16 | what) + data], files)

    @staticmethod
    def now():
        return int(time.time() * 1000) & 0xFFFFFFFF


class Mouse(Hand):
    def __init__(self):
        super().__init__("zwlr_virtual_pointer_manager_v1")
        self.send(4, 0, struct.pack("<II", 0, 5))

    def move(self, by):
        self.send(5, 0, struct.pack("<Iii", self.now(), int(by[0] * 256), int(by[1] * 256)))
        self.send(5, 4, b"")

    def button(self, down):
        self.send(5, 2, struct.pack("<III", self.now(), 0x110, down))
        self.send(5, 4, b"")


class Keyboard(Hand):
    # The number of each key, and what holding it adds.
    KEYS = {"Escape": (1, 0), "Return": (28, 0), "a": (30, 0), "Shift_L": (42, 1), "Control_L": (29, 4), "Alt_L": (56, 8)}
    LAYOUT = (b'xkb_keymap { xkb_keycodes { include "evdev+aliases(qwerty)" }; xkb_types { include "complete" }; '
              b'xkb_compat { include "complete" }; xkb_symbols { include "pc+us+inet(evdev)" }; };\0')

    def __init__(self):
        super().__init__("wl_seat", "zwp_virtual_keyboard_manager_v1")
        self.send(5, 0, struct.pack("<II", 4, 6))
        with tempfile.TemporaryFile() as file:
            file.write(self.LAYOUT)
            file.flush()
            self.send(6, 0, struct.pack("<II", 1, len(self.LAYOUT)), [file.fileno()])
        # The first key of another keyboard gets lost on the way to the app.
        self.press("Shift_L")
        time.sleep(0.5)

    def press(self, *names):
        """All of them together, let go in the other order."""
        held = 0
        for down, order in ((1, names), (0, names[::-1])):
            for name in order:
                number, adds = self.KEYS[name]
                held += adds if down else -adds
                self.send(6, 1, struct.pack("<III", self.now(), number, down))
                self.send(6, 2, struct.pack("<IIII", held, 0, 0, 0))
                time.sleep(0.05)


class Desktop:
    """What both desktops share. A window is a dict with address, title, at, size and pid."""

    def __init__(self, layout):
        self.layout = layout
        os.makedirs("/tmp/.X11-unix", exist_ok=True)
        os.chmod("/tmp/.X11-unix", 0o1777)
        self.begin(os.environ["XDG_RUNTIME_DIR"])
        self.x11 = X11()

    @staticmethod
    def start(name, command, **env):
        with open(f"/check/out/{name}.log", "w") as log:
            subprocess.Popen(command, stdout=log, stderr=log, stdin=subprocess.DEVNULL, env={**os.environ, **env})

    def window(self, which):
        for window in self.windows():
            title = window["title"]
            main = title.endswith("Ghostex") and not title.startswith("Settings")
            kind = "main" if main else "settings" if "Settings" in title else "page" if PAGE_TITLE in title else \
                "popup" if title in CHAT_TITLES else "prompt" if title == "Prompt" else \
                "editor" if title == "Edit screenshot" else ""
            if kind == which:
                return window
        return None

    def seen_on(self, window):
        """The screen that shows enough of the window's top to see and drag it."""
        if not self.shown(window):
            return None
        (x, y), (width, _) = window["at"], window["size"]
        for name, (left, top, wide, high) in self.screens().items():
            across = min(x + width, left + wide) - max(x, left)
            if across >= min(width, 160) and y >= top - 2 and y + 40 <= top + high:
                return name
        return None


class Hyprland(Desktop):
    def begin(self, runtime):
        layout = self.layout
        with open("/tmp/sway.conf", "w") as file:
            file.write("output HEADLESS-1 resolution 1280x720\nxwayland disable\n")
        rules = "\n".join(
            f'hl.monitor({{ output = "{name}", mode = "{w}x{h}@60", position = "{x}x{y}", scale = {scale} }})'
            for name, x, y, w, h, scale in layout["screens"])
        with open("/tmp/hyprland.lua", "w") as file:
            file.write(rules + """
hl.config({ ecosystem = { no_update_news = true, no_donation_nag = true }, misc = { disable_hyprland_logo = true },
            xwayland = { force_zero_scaling = true }, animations = { enabled = false } })
""")
        # Hyprland wants a desktop to run in or a real screen. Sway is one without a screen.
        self.start("sway", ["sway", "--unsupported-gpu", "-c", "/tmp/sway.conf"], LD_PRELOAD="/check/xdg6.so",
                   WLR_BACKENDS="headless", WLR_LIBINPUT_NO_DEVICES="1")
        wait_for("the outer desktop", lambda: os.path.exists(runtime + "/wayland-1"), 15)
        self.start("hyprland", ["Hyprland", "--config", "/tmp/hyprland.lua"], WAYLAND_DISPLAY="wayland-1")
        control = wait_for("Hyprland", lambda: glob.glob(runtime + "/hypr/*/.socket.sock"), 15)[0]
        os.environ["HYPRLAND_INSTANCE_SIGNATURE"] = control.split("/")[-2]
        x11 = wait_for("Xwayland", lambda: re.findall(r"X(\d+)(?= )", " ".join(os.listdir("/tmp/.X11-unix")) + " "), 15)[0]
        os.environ.update(WAYLAND_DISPLAY="wayland-2", DISPLAY=":" + x11,
                          XDG_CURRENT_DESKTOP="Hyprland", XDG_SESSION_TYPE="wayland")
        for name, *_ in layout["screens"]:
            wait_for("Hyprland's answer", lambda n=name: "ok" in run("hyprctl", "output", "create", "headless", n), 10)
        time.sleep(0.4)
        run("hyprctl", "eval", 'hl.monitor({ output = "WAYLAND-1", disabled = true })')
        time.sleep(0.6)
        self.focus_screen(layout["main"])

    @staticmethod
    def ask(what):
        return json.loads(run("hyprctl", what, "-j"))

    @staticmethod
    def do(action):
        answer = run("hyprctl", "dispatch", action).strip()
        if answer != "ok":
            raise RuntimeError(f"Hyprland refused {action}: {answer}")

    def focus_screen(self, name):
        self.do(f'hl.dsp.focus({{ monitor = "{name}" }})')

    def screens(self):
        return {s["name"]: (s["x"], s["y"], s["width"] / s["scale"], s["height"] / s["scale"]) for s in self.ask("monitors")}

    def windows(self):
        return [window for window in self.ask("clients") if window["mapped"] and not window["hidden"]]

    def pointer(self):
        return [float(number) for number in run("hyprctl", "cursorpos").split(",")]

    def point(self, to):
        self.mouse = getattr(self, "mouse", None) or Mouse()
        now = self.pointer()
        self.mouse.move((to[0] - now[0], to[1] - now[1]))
        time.sleep(0.4)

    def press(self, *keys):
        self.keyboard = getattr(self, "keyboard", None) or Keyboard()
        self.keyboard.press(*keys)

    def drag(self, start, by):
        """With the left mouse button, in Hyprland's units."""
        self.point(start)
        # Hyprland looks for the window under the mouse only when the mouse moves, and a hand is never quite still.
        self.mouse.move((1, 0))
        self.mouse.move((-1, 0))
        time.sleep(0.1)
        self.mouse.button(1)
        time.sleep(0.2)
        for share in DRAG_STEPS:
            self.mouse.move((by[0] * share, by[1] * share))
            time.sleep(0.03)
        time.sleep(0.2)
        self.mouse.button(0)
        wanted = (start[0] + by[0], start[1] + by[1])
        if max(abs(a - b) for a, b in zip(self.pointer(), wanted)) > 3:
            raise RuntimeError(f"the mouse went to {self.pointer()}, not {wanted}")

    def button(self):
        return next((window for window in self.windows() if window["title"] in BUTTON_TITLES and BUTTON_SIZE(*window["size"])), None)

    def plug(self, name, x, y, width, height, scale):
        run("hyprctl", "eval", f'hl.monitor({{ output = "{name}", mode = "{width}x{height}@60", position = "{x}x{y}", scale = {scale} }})')
        run("hyprctl", "output", "create", "headless", name)

    def shown(self, window):
        """On a workspace that a screen shows now."""
        shows = [screen[kind]["name"] for screen in self.ask("monitors") for kind in ("activeWorkspace", "specialWorkspace")]
        return window["workspace"]["name"] in shows

    def picture(self, name):
        for screen in self.screens():
            run("grim", "-o", screen, "-s", "0.5", "-t", "jpeg", f"/check/out/{name}-{screen}.jpg")

    def settle_main(self, window):
        if window["floating"]:
            self.do(f'hl.dsp.window.float({{ action = "disable", window = "address:{window["address"]}" }})')

    def float(self, window):
        """Now and at every start, as on a workspace where all windows float. By itself Ghostex's main window floats or not
        by the title it has when Hyprland first sees it."""
        run("hyprctl", "eval", 'hl.window_rule({ match = { class = "^(ghostex)$" }, float = true })')
        self.do(f'hl.dsp.window.float({{ action = "enable", window = "address:{window["address"]}" }})')
        time.sleep(0.4)

    def activate(self, window):
        self.focus_screen(self.layout["main"])
        self.do(f'hl.dsp.focus({{ window = "address:{window["address"]}" }})')

    def close(self, window):
        self.do(f'hl.dsp.window.close({{ window = "address:{window["address"]}" }})')

    def leave_on(self, window, screen, size):
        address = window["address"]
        left, top, *_ = self.screens()[screen]
        self.do(f'hl.dsp.window.move({{ monitor = "{screen}", window = "address:{address}" }})')
        time.sleep(0.4)
        if size:
            self.do(f'hl.dsp.window.resize({{ x = {size[0]}, y = {size[1]}, window = "address:{address}" }})')
            time.sleep(0.2)
        self.do(f'hl.dsp.window.move({{ x = {int(left) + 130}, y = {int(top) + 120}, window = "address:{address}" }})')

    def unplug(self, screen):
        run("hyprctl", "output", "remove", screen)


class Plasma(Desktop):
    """KDE's window manager alone, with screens that exist only for it."""

    def begin(self, runtime):
        os.makedirs(os.path.expanduser("~/.config"), exist_ok=True)
        with open(os.path.expanduser("~/.config/kwinrc"), "w") as file:
            file.write("[Xwayland]\nXwaylandEisNoPrompt=true\n")
        os.environ.update(XDG_CURRENT_DESKTOP="KDE", KDE_FULL_SESSION="true", XDG_SESSION_TYPE="wayland")
        screens, self.gone = self.layout["screens"], set()
        self.names = {name: f"Virtual-{number}" for number, (name, *_) in enumerate(screens)}
        self.start("kwin", ["kwin_wayland", "--virtual", "--width", str(screens[0][3]), "--height", str(screens[0][4]),
                            "--output-count", str(len(screens)), "--no-global-shortcuts", "--no-lockscreen", "--xwayland",
                            "--socket", "wayland-k"], KWIN_SCREENSHOT_NO_PERMISSION_CHECKS="1")
        wait_for("KWin", lambda: os.path.exists(runtime + "/wayland-k"), 15)
        os.environ["WAYLAND_DISPLAY"] = "wayland-k"
        self.set_up_x11()
        run("kscreen-doctor", *(f"output.{self.names[name]}.position.{x},{y}" for name, x, y, *_ in screens))
        time.sleep(0.8)

    @staticmethod
    def set_up_x11():
        def server():
            for folder in glob.glob("/proc/[0-9]*"):
                try:
                    with open(folder + "/cmdline") as file:
                        words = file.read().split("\0")
                except OSError:
                    continue
                if os.path.basename(words[0]) == "Xwayland":
                    return words
            return None

        number = wait_for("KWin's X11", lambda: re.findall(r"X(\d+)(?= )", " ".join(sorted(os.listdir("/tmp/.X11-unix"))) + " "), 15)[0]
        os.environ["DISPLAY"] = ":" + number
        # KWin starts it with the first X11 program.
        subprocess.run([sys.executable, "-c", "import ctypes; x = ctypes.CDLL('libX11.so.6'); x.XOpenDisplay.restype = ctypes.c_void_p; "
                        "x.XOpenDisplay(None)"], timeout=20, check=False)
        words = wait_for("Xwayland", server, 15)
        if "-auth" in words:
            os.environ["XAUTHORITY"] = words[words.index("-auth") + 1]

    def screens(self):
        """From the X server: kscreen-doctor goes on naming the old place of a screen that moved because another one went."""
        there = self.x11.screens()
        names = [name for name in self.names if name not in self.gone]
        placed = {name: (x, y) for name, x, y, *_ in self.layout["screens"]}
        if len(there) != len(names):
            raise RuntimeError(f"KWin has {len(there)} screens, not {len(names)}")
        if len(names) == 1:
            return {names[0]: there[0]}
        return {name: next(screen for screen in there if screen[:2] == placed[name]) for name in names}

    def windows(self):
        return self.x11.windows()

    def button(self):
        return self.x11.button()

    def drag(self, start, by):
        self.x11.drag(start, by)

    def focus_screen(self, name):
        """KWin opens a window that asks for a place there, whatever screen is in use."""

    def float(self, window):
        """Every window floats."""

    def shown(self, window):
        """Not minimized."""
        return self.x11.atom("_NET_WM_STATE_HIDDEN").value not in self.x11.read(ctypes.c_ulong(window["address"]), "_NET_WM_STATE")

    def picture(self, name):
        """Both screens in one picture, half as large. Only with python-dbus."""
        try:
            import dbus
        except ImportError:
            return
        kwin = dbus.Interface(dbus.SessionBus().get_object("org.kde.KWin", "/org/kde/KWin/ScreenShot2"), "org.kde.KWin.ScreenShot2")
        with tempfile.TemporaryFile() as file:
            reader, writer = os.pipe()
            copy = threading.Thread(target=lambda: shutil.copyfileobj(os.fdopen(reader, "rb"), file))
            copy.start()
            about = kwin.CaptureWorkspace({}, dbus.types.UnixFd(writer))
            os.close(writer)
            copy.join()
            file.seek(0)
            pixels = file.read()
        width, height, line = int(about["width"]), int(about["height"]), int(about["stride"])
        rows = b""
        for y in range(0, height, 2):
            row = pixels[y * line: y * line + width * 4]
            small = bytearray(width // 2 * 3)
            small[0::3], small[1::3], small[2::3] = row[0::8], row[1::8], row[2::8]
            rows += b"\0" + small

        def chunk(kind, data):
            return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))

        with open(f"/check/out/{name}.png", "wb") as png:
            png.write(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", width // 2, height // 2, 8, 2, 0, 0, 0))
                      + chunk(b"IDAT", zlib.compress(rows, 1)) + chunk(b"IEND", b""))

    def settle_main(self, window):
        left, top, wide, high = self.screens()[self.layout["main"]]
        self.x11.place(window["address"], left + 60, top + 60, wide - 200, high - 200)

    def activate(self, window):
        self.x11.tell(window["address"], "_NET_ACTIVE_WINDOW", 2)

    def press(self, *keys):
        self.x11.press(*keys)

    def close(self, window):
        self.x11.tell(window["address"], "_NET_CLOSE_WINDOW", 0, 2)

    def leave_on(self, window, screen, size):
        left, top, *_ = self.screens()[screen]
        self.x11.place(window["address"], left + 130, top + 120, *(size or window["size"]))

    def unplug(self, screen):
        run("kscreen-doctor", f"output.{self.names[screen]}.disable")
        self.gone.add(screen)


class Room:
    SIZES = {"page": (1100, 800), "popup": (700, 640), "main": (1400, 900), "editor": (1200, 800)}

    def __init__(self, layout):
        self.desktop = (Plasma if layout.get("kde") else Hyprland)(layout)
        self.layout = layout
        self.results = []

    def check(self, what, ok, note=""):
        self.results.append({"what": what, "ok": bool(ok), "note": str(note)[:300]})
        with open("/check/out/so-far.json", "w") as file:
            json.dump(self.results, file)

    def start_app(self, settle=True):
        # A window manager opens windows on the screen in use.
        self.desktop.focus_screen(self.layout["main"])
        Desktop.start("ghostex", ["ghostex"])
        main = wait_for("Ghostex's window", lambda: self.desktop.window("main"), 60)
        time.sleep(1)
        if settle:
            self.desktop.settle_main(main)
        time.sleep(1)
        self.desktop.x11.press("Shift_L")
        time.sleep(0.5)

    def app_pid(self):
        window = self.desktop.window("main")
        return window and window["pid"]

    def end_app(self):
        pid = self.app_pid()
        os.kill(pid, 15)
        wait_for("Ghostex's end", lambda: not os.path.exists(f"/proc/{pid}"), 20)

    def open(self, which, seconds=12):
        self.desktop.activate(self.desktop.window("main"))
        time.sleep(0.4)
        if which == "settings":
            run("ghostex", "settings", "open")
        else:
            # Next Waiting Page or Question, Session: Popout, and Capture's prompt box. The first key after a start can get lost.
            keys = {"page": ("Control_L", "Alt_L", "Shift_L", "n"), "popup": ("Control_L", "Alt_L", "o"),
                    "prompt": ("Control_L", "Alt_L", "Shift_L", "t")}[which]
            # But the second one closes a session's window that was only slow to open.
            for _ in range(2):
                self.desktop.x11.press(*keys)
                try:
                    wait_for("the window", lambda: self.desktop.window(which), 10)
                    break
                except RuntimeError:
                    pass
        wait_for(f"the {which} window", lambda: self.desktop.window(which), seconds)
        # Placed, and looked at once more by Ghostex after a second.
        time.sleep(1.6)
        return self.desktop.window(which)

    def close(self, which):
        window = self.desktop.window(which)
        if window:
            self.desktop.close(window)
            wait_for(f"the end of the {which} window", lambda: not self.desktop.window(which), 8)
            time.sleep(0.4)

    def leave_on(self, which, name, screen):
        self.desktop.leave_on(self.desktop.window(which), screen, self.SIZES.get(which))
        # Ghostex saves a place once the window has been still for a moment.
        time.sleep(1.5)
        window = self.desktop.window(which)
        # Without this the checks after it would pass and mean nothing.
        self.judge(f"{name} stays where it is moved to", window, screen)
        return window

    def judge(self, what, window, screen=None, like=None, which=""):
        """In sight, on `screen`, and where and as large as `like`."""
        if not window:
            return self.check(what, False, "no window")
        seen = self.desktop.seen_on(window)
        place = f"at {window['at']}, size {window['size']}"
        if not seen:
            return self.check(what, False, f"{'on no screen' if self.desktop.shown(window) else 'minimized or on a hidden workspace'}: {place}")
        if screen and seen != screen:
            return self.check(what, False, f"on screen {seen}, not {screen}: {place}")
        near = lambda a, b: all(abs(x - y) <= 4 for x, y in zip(a, b))
        # The button is as wide as the numbers beside it need.
        sized = which == "button" or near(window["size"], like["size"]) if like else True
        if like and not (sized and near(window["at"], like["at"])):
            return self.check(what, False, f"{place}, but was left at {like['at']}, size {like['size']}")
        return self.check(what, True, f"on screen {seen}: {place}")

    def drag_button(self, screen):
        """Moves Capture's button with the mouse to about the middle of `screen`."""
        (x, y), (width, height) = self.desktop.button()["at"], self.desktop.button()["size"]
        left, top, wide, high = self.desktop.screens()[screen]
        # The icon is at the right end of the window, beside the numbers.
        start = (x + width - height / 2, y + height / 2)
        self.desktop.drag(start, (left + wide / 2 - start[0], top + high / 2 - start[1]))
        time.sleep(1.5)

    def screens_become(self, count, change):
        """Judging windows by a screen that did not come or go would blame Ghostex for it."""
        change()
        wait_for(f"a desktop with {count} screen(s)", lambda: len(self.desktop.x11.screens()) == count, 10)
        time.sleep(1.5)

    def prompt_box(self, screen):
        """Capture's prompt box opens in the middle of one screen, and then where it was left."""
        prompt = self.open("prompt")
        self.desktop.picture("prompt")
        (x, y), (width, height) = prompt["at"], prompt["size"]
        whole = any(left <= x and top <= y and x + width <= left + wide and y + height <= top + high
                    for left, top, wide, high in self.desktop.screens().values())
        self.check("Capture's prompt box is whole on one screen", whole, f"at {prompt['at']}, size {prompt['size']}")
        left = self.leave_on("prompt", "Capture's prompt box", screen)
        self.escape("prompt")
        self.judge("Capture's prompt box opens where it was left", self.open("prompt"), screen, left)
        self.close("prompt")
        try:
            prompt = self.open("prompt")
        except RuntimeError:
            prompt = None
        self.judge("Capture's prompt box opens again after the window manager closed it", prompt, screen, left)
        if not self.layout.get("kde"):
            self.area_from_prompt_box()
        if self.desktop.window("prompt"):
            self.escape("prompt")

    def area_from_prompt_box(self):
        """The box hides for an area picture, and has the keyboard again after Escape."""
        what = "Capture's prompt box has the keyboard again after an area picture"
        if not self.desktop.window("prompt"):
            return self.check(what, False, "not tried: there is no prompt box")
        self.desktop.activate(self.desktop.window("prompt"))
        time.sleep(0.5)
        covers, _ = self.open_area()
        self.desktop.press("Escape")
        time.sleep(2)
        in_use = json.loads(run("hyprctl", "-j", "activewindow") or "{}").get("title") or "no window"
        self.check(what, covers and not self.covers() and in_use == "Prompt",
                   f"the keyboard is with {in_use}" if covers else "no area picture opened")

    def escape(self, which):
        """Ends a window of Capture's as a user does."""
        self.desktop.activate(self.desktop.window(which))
        time.sleep(0.4)
        self.desktop.press("Escape")
        wait_for(f"the end of the {which} window", lambda: not self.desktop.window(which), 5)
        time.sleep(0.4)

    def open_area(self, press=None):
        """The windows over the screens, and the screens without one."""
        (press or self.desktop.press)("Control_L", "Alt_L", "Shift_L", "a")
        near = lambda one, other: all(abs(a - b) <= 2 for a, b in zip(one, other))
        # They open once all screens are photographed: 4 seconds after the keys in a debug build.
        for _ in range(12):
            time.sleep(1)
            covers = self.covers()
            bare = [name for name, screen in self.desktop.screens().items() if not any(near(cover, screen) for cover in covers)]
            if not bare:
                break
        return covers, bare

    def covers(self):
        least = min(high for *_, high in self.desktop.screens().values()) / 2
        return [[*window["at"], *window["size"]] for window in self.desktop.windows()
                if (not window["title"] or window["title"].startswith("Ghostex Capture")) and window["size"][1] > least]

    def escape_area(self, what, wanted):
        """Escape ends it, and one of the windows `wanted` has the keyboard again."""
        self.desktop.press("Escape")
        time.sleep(1.5)
        covers = self.covers()
        in_use = json.loads(run("hyprctl", "-j", "activewindow") or "{}")
        self.check(what, not covers and in_use.get("address") in [window["address"] for window in wanted],
                   f"still there: {covers}" if covers else f"the keyboard is with {in_use.get('title') or 'no window'}")
        return not covers

    def other_app(self):
        """A window of another app, one without X11, in front."""
        app = subprocess.Popen(["foot", "-T", "another app", "sleep", "600"], stderr=subprocess.DEVNULL)
        window = wait_for("the other app", lambda: next((w for w in self.desktop.windows() if w["title"] == "another app"), None), 8)
        self.desktop.activate(window)
        time.sleep(0.5)
        return app, window

    def area_picture(self, home, screen):
        """Covers every screen, hears Escape, and takes what is drawn on `screen`. The last step: it may stay open."""
        def middle(name):
            left, top, width, height = self.desktop.screens()[name]
            return left + width / 2, top + height / 2

        main = self.desktop.window("main")
        self.desktop.activate(main)
        self.desktop.point(middle(home))
        covers, bare = self.open_area()
        self.desktop.picture("area")
        self.check("Capture's area picture covers every screen", not bare, f"not {', '.join(bare)}: {covers}" if bare else covers)
        self.desktop.point(middle(screen))
        ended = self.escape_area("Escape ends Capture's area picture with the mouse on the other screen", [main])
        for what, closes in (("Escape ends it over another app", False), ("Escape ends it when the app before it has closed", True)):
            if not ended:
                self.check(what, False, "not tried: the area picture is still open")
                continue
            app, window = self.other_app()
            # Wayland keys go to foot and XTest is dropped while X11 has no focus, so Hyprland sends the shortcut to Ghostex.
            covers, bare = self.open_area(lambda *_: self.desktop.do(
                f'hl.dsp.send_shortcut({{ mods = "CTRL ALT SHIFT", key = "A", window = "address:{main["address"]}" }})'))
            if bare:
                self.check(what, False, f"the area picture did not cover {', '.join(bare)}: {covers}")
                ended = not covers
                app.kill()
                app.wait()
                time.sleep(0.5)
                continue
            if closes:
                app.kill()
                time.sleep(0.5)
            # Which window comes after one that closed is Hyprland's choice.
            ended = self.escape_area(what, [w for w in self.desktop.windows() if w["size"][1] > 150 and "Capture" not in w["title"]]
                                     if closes else [window])
            app.kill()
            app.wait()
            time.sleep(0.5)
        takes, again, name = ("Capture's area picture takes what was drawn on the other screen",
                              "Capture's area picture has the same area again", "Capture's picture editor")
        rest = [takes, f"{name} stays where it is moved to", again, f"{name} opens where it was left"]
        if not ended:
            return [self.check(what, False, "not tried: the area picture is still open") for what in rest]
        self.desktop.activate(main)
        left, top, *_ = self.desktop.screens()[screen]
        # The app takes the scale of the screen in use, so this is where it changes under the picture.
        self.desktop.point((left + 200, top + 150))
        self.open_area()
        self.desktop.drag((left + 200, top + 150), (600, 400))
        time.sleep(0.5)
        self.desktop.picture("area-drawn")
        self.desktop.press("Return")
        time.sleep(3)
        self.pictures(takes, screen, 1)
        if not self.desktop.window("editor"):
            return [self.check(what, False, "not tried: the picture editor didn't open") for what in rest[1:]]
        editor = self.leave_on("editor", name, screen)
        self.escape("editor")
        self.desktop.activate(main)
        time.sleep(1)
        self.open_area()
        self.desktop.press("Return")
        time.sleep(3)
        self.desktop.picture("editor")
        self.pictures(again, screen, 2)
        self.judge(f"{name} opens where it was left", self.desktop.window("editor"), screen, editor)

    def pictures(self, what, screen, count):
        """There are so many, each of 600 x 400 points of `screen`."""
        scale = next(scale for name, *_, scale in [*self.layout["screens"], self.layout.get("later", ("", 1))] if name == screen)
        taken = []
        for path in glob.glob(os.path.expanduser("~/Pictures/Screenshots/*.png")):
            with open(path, "rb") as file:
                taken.append(struct.unpack(">II", file.read(24)[16:]))
        right = [size for size in taken if abs(size[0] - 600 * scale) <= 3 and abs(size[1] - 400 * scale) <= 3]
        self.check(what, len(right) == len(taken) == count,
                   f"pictures of {taken or 'nothing'}, drawn were {600 * scale:.0f} x {400 * scale:.0f}")

    def hidden_page(self, main, other):
        """A click in Ghostex hides a Live page, and it comes back where it was moved to, not where it opened."""
        page = self.open("page")
        self.back_from_hiding("Live page comes back where it opened", other, page)
        page = self.leave_on("page", "Live page on the main window's screen", main)
        self.back_from_hiding("Live page comes back where the window manager moved it to", main, page, 6)
        page = self.desktop.window("page")
        if page and self.desktop.seen_on(page):
            # The top edge is the page's own: Ghostex moves the window then.
            (x, y), (wide, _) = page["at"], page["size"]
            left, top, *_ = self.desktop.screens()[other]
            self.desktop.drag((x + wide * 0.4, y + 14), (left + 260 - x, top + 200 - y))
            time.sleep(1.5)
        page = self.desktop.window("page")
        self.desktop.picture("page-dragged")
        self.judge("Live page goes where its top edge is dragged", page, other)
        self.back_from_hiding("Live page comes back where its top edge was dragged", other, page)
        self.close("page")

    def back_from_hiding(self, what, screen, like, times=3):
        """More than once, because it didn't always go wrong at the first."""
        page = like
        for _ in range(times):
            (left, top), (wide, high) = self.desktop.window("main")["at"], self.desktop.window("main")["size"]
            self.desktop.drag((left + wide - 500, top + high - 420), (0, 0))
            wait_for("the Live page to hide", lambda: not self.desktop.window("page"), 8)
            page = self.open("page")
            time.sleep(1)
            page = self.desktop.window("page")
            if not page or page["at"] != like["at"]:
                break
        self.judge(what, page, screen, like)

    def unplug_again(self, main, other):
        """The button has a place on each screen now, the same one: only the workspace is another."""
        plug = next(screen for screen in self.layout["screens"] if screen[0] == other)
        self.screens_become(2, lambda: self.desktop.plug(*plug))
        time.sleep(2)
        for screen in (main, other):
            self.drag_button(screen)
            time.sleep(1)
        self.screens_become(1, lambda: self.desktop.unplug(other))
        time.sleep(2)
        self.judge("Capture's button is on the screen that is left when the other goes again", self.desktop.button(), main)

    def play(self):
        main, other = self.layout["main"], self.layout["other"]
        names = {"page": "Live page", "settings": "Settings", "popup": "the session's own window"}
        self.start_app()
        run("ghostex", "settings", "set", "ghostexCaptureEnabled", "true")
        if "later" in self.layout:
            self.screens_become(2, lambda: self.desktop.plug(*self.layout["later"]))
        left = {}
        for which, name in names.items():
            self.judge(f"{name} opens in sight", self.open(which), main)
            left[which] = self.leave_on(which, name, other)
            self.close(which)
        button = wait_for("Capture's button", self.desktop.button, 10)
        self.judge("Capture's button is in sight", button)
        asked = other
        if self.desktop.seen_on(button):
            # There and back: between screens with different scales it got lost only now and then.
            for asked in (other, main, other, main, other):
                self.drag_button(asked)
                button = self.desktop.button()
                if not button or self.desktop.seen_on(button) != asked:
                    break
        left["button"] = self.desktop.button()
        self.judge("Capture's button goes where the mouse drags it", left["button"], asked)
        self.prompt_box(other)
        if self.layout.get("unplug"):
            self.screens_become(1, lambda: self.desktop.unplug(other))
        for start in ("", " after a new start"):
            if start:
                pid = self.app_pid()
                self.check("Ghostex still runs", pid)
                self.end_app()
                self.start_app()
                time.sleep(1.5)
            for which, name in reversed(names.items()):
                # Its session's own window was open at the end and comes back by itself.
                window = self.desktop.window(which) if start and which == "popup" else self.open(which)
                self.desktop.picture(f"{which}{'-new-start' if start else ''}")
                if self.layout.get("unplug"):
                    self.judge(f"{name} opens over the main window when its screen is gone{start}", window, main)
                else:
                    self.judge(f"{name} opens where it was left{start}", window, other, left[which])
                if which != "popup":
                    self.close(which)
            if self.layout.get("unplug"):
                self.judge(f"Capture's button is on the screen that is left{start}", self.desktop.button(), main)
            else:
                self.judge(f"Capture's button is where it was left{start}", self.desktop.button(), other, left["button"], "button")
        if not self.layout.get("unplug"):
            self.hidden_page(main, other)
        elif not self.layout.get("kde"):
            self.unplug_again(main, other)
        self.desktop.float(self.desktop.window("main"))
        if not self.layout.get("unplug"):
            left = self.leave_on("main", "The main window", other)
            self.end_app()
            self.start_app(settle=False)
            time.sleep(1.5)
            self.desktop.picture("main-new-start")
            self.judge("The main window opens where it was left after a new start", self.desktop.window("main"), other, left)
        # KDE asks the user first, in a dialog these rooms don't have.
        if not self.layout.get("unplug") and not self.layout.get("kde"):
            self.area_picture(main, other)


def seed(room):
    """Makes the profile all layouts start from: a project, a chat and a Live page that waits for an answer."""
    project = os.path.expanduser("~/garden")
    os.makedirs(project)
    seen = {"firstLaunchSetupSeenRevision": "2026-08-24-onboarding-redesign", "firstLaunchSetupComplete": True,
            "osIntegrationOnboardingSeen": True, "tipsAndTricksSeen": True, "introVideoSeen": True,
            "highlightedFeaturesSeenRevision": "9999", "agentHooksDeclined": ["claude"]}
    for folder in (STATE, STATE + "/state"):
        os.makedirs(folder, exist_ok=True)
        with open(folder + "/gpui-first-run-onboarding-state.json", "w") as file:
            json.dump(seen, file)
    run("git", "init", "-q", project)
    room.start_app()
    # A release package fetches the web engine at its first start, a local build has it beside the program.
    if not os.path.exists("/opt/ghostex/libcef.so"):
        engine = os.path.expanduser("~/.local/share/ghostex/components/cef/*/*/libcef.so")
        wait_for("the web engine", lambda: glob.glob(engine), 240)
    added = run("ghostex", "add-project", project, "--json")
    project_id = re.search(r'"(?:projectId|id)"\s*:\s*"([^"]+)"', added)
    if not project_id:
        raise RuntimeError(f"the project was not added: {added[-300:]}")
    run("ghostex", "settings", "set", "agentsInTerminal", "rarely")
    made = run("ghostex", "create-agent", "claude", "--project-id", project_id.group(1), "--json", timeout=60)
    chat = re.search(r'"zmxName"\s*:\s*"(S\w+)-(P\w+)-(G\w+)"', made)
    if not chat:
        raise RuntimeError(f"no chat was made: {made[-600:]}")
    chat = ":".join(chat.groups())
    run("ghostex", "focus", chat)
    said = run("ghostex", "send-session-chat-message", chat, "Show me the plan", timeout=60)
    try:
        wait_for("the Live page's card", lambda: "```visual" in run("ghostex", "read-session-chat", chat, "--all"), 40)
    except RuntimeError as problem:
        raise RuntimeError(f"{problem}; the message: {said[-200:]}; the chat: {run('ghostex', 'read-session-chat', chat, '--all')[-300:]}") from None
    time.sleep(2)
    room.desktop.picture("seed")
    room.judge("the Live page opens", room.open("page", 25))
    room.close("page")
    room.end_app()


def crashes():
    """What Ghostex wrote down when it crashed in this room."""
    said = []
    for report in glob.glob(STATE + "/logs/crash-reports/pending*.json"):
        with open(report) as file:
            said.append(json.load(file).get("message", "no message"))
    return said


def inside(name):
    room, problem = None, ""
    try:
        # The room has a loopback of its own, so no Ghostex can answer there before this one starts.
        with socket.socket() as probe:
            if probe.connect_ex(("127.0.0.1", REAL_SERVER_PORT)) == 0:
                raise RuntimeError("a real Ghostex server answers in the sealed room; nothing was started")
        room = Room(LAYOUTS.get(name, ONE_SCREEN))
        seed(room) if name == "seed" else room.play()
    except Exception as error:  # noqa: BLE001: whatever stops the room is its result
        problem = f"{type(error).__name__}: {error}"
        if room:
            with contextlib.suppress(Exception), open("/check/out/stopped.txt", "w") as file:
                file.write(run("ps", "-eo", "pid,ppid,etimes,args"))
                file.write(json.dumps(room.desktop.windows(), indent=1))
                room.desktop.picture("stopped")
    crashed = crashes()
    logs = STATE + "/logs"
    if os.path.isdir(logs):
        shutil.copytree(logs, "/check/out/logs", dirs_exist_ok=True)
    with open("/check/out/result.json", "w") as file:
        json.dump({"checks": room.results if room else [], "problem": problem, "crashes": crashed}, file, indent=1)


# ---------------------------------------------------------------------------------------------------
# Outside: the rooms.


class NotRun(Exception):
    """The check could not be made, which says nothing about Ghostex."""


def graphics_memory_free():
    """In megabytes, or None where the card has no memory of its own or doesn't say."""
    if shutil.which("nvidia-smi"):
        said = run("nvidia-smi", "--query-gpu=memory.free", "--format=csv,noheader,nounits").split()
        if said and said[0].isdigit():
            return int(said[0])
    for total in glob.glob("/sys/class/drm/card*/device/mem_info_vram_total"):
        with open(total) as all_of_it, open(total.replace("_total", "_used")) as used:
            size = int(all_of_it.read())
            if size > 2 << 30:
                return (size - int(used.read())) >> 20
    return None


def rooms_at_once():
    with open("/proc/meminfo") as file:
        main_memory = int(re.search(r"MemAvailable:\s+(\d+)", file.read()).group(1)) // 1024
    graphics = graphics_memory_free()
    rooms = min(MOST_ROOMS, (main_memory - LEFT_FREE_MAIN) // ROOM_NEEDS_MAIN)
    rooms = rooms if graphics is None else min(rooms, (graphics - LEFT_FREE) // ROOM_NEEDS)
    if rooms < 1:
        raise NotRun(f"too little memory is free: {main_memory} MB, a room needs {ROOM_NEEDS_MAIN} and {LEFT_FREE_MAIN} stay free; on the "
                     f"graphics card {graphics} MB, a room needs {ROOM_NEEDS} and {LEFT_FREE} stay free")
    return rooms


def checks_in(name):
    """How many checks a room that ran to its end has."""
    if name == "seed":
        return 1
    if LAYOUTS[name].get("kde"):
        return 21 if LAYOUTS[name].get("unplug") else 28
    return 23 if LAYOUTS[name].get("unplug") else 37


def verdict(result):
    """PASS, FAIL when Ghostex did something wrong, STOPPED when the room didn't get to its end and nothing is known."""
    if any(not check["ok"] for check in result["checks"]) or any(NO_GRAPHICS_MEMORY not in crash for crash in result["crashes"]):
        return "FAIL"
    if result["problem"] or result["crashes"] or len(result["checks"]) < checks_in(result["layout"]):
        return "STOPPED"
    return "PASS"


def find_app(given, work):
    if os.path.isfile(given):
        os.makedirs(work + "/app")
        subprocess.run(["tar", "-C", work + "/app", "-xf", given], check=True)
        given = work + "/app"
    for folder in (given, given + "/opt/ghostex"):
        if os.path.exists(folder + "/gxserver/bin/ghostex") and os.path.exists(folder + "/Ghostex"):
            return os.path.realpath(folder)
    raise NotRun(f"{given} holds no built Linux app")


def plasma():
    """KDE's window manager for the rooms, never installed: "" when the system has it, a folder to lay over /usr when
    Arch's packages can be fetched, None when there is no way to have it."""
    if shutil.which("kwin_wayland") and shutil.which("kscreen-doctor"):
        return ""
    if not shutil.which("pacman"):
        return None
    wanted = subprocess.run(["pacman", "-Sp", "--print-format", "%l %h", "kwin", "libkscreen"], capture_output=True, text=True).stdout
    packages = [line.split() for line in wanted.splitlines()]
    # file:// is one that pacman has fetched before. One left out would let KWin fail as if Ghostex had.
    if not packages or not all(len(package) == 2 and package[0].startswith(("https://", "file://")) for package in packages):
        return None
    names = sorted(f"{os.path.basename(address)} {checksum}" for address, checksum in packages)
    folder = f"{CACHE}/kde-{hashlib.sha256(' '.join(names).encode()).hexdigest()[:12]}"
    if os.path.exists(folder + "/usr"):
        return folder + "/usr"
    for old in glob.glob(CACHE + "/kde-*"):
        shutil.rmtree(old)
    os.makedirs(folder + "/new")

    def fetch(package):
        address, checksum = package
        file = f"{folder}/new/{os.path.basename(address)}"
        if address.startswith("file://"):
            shutil.copy(address.removeprefix("file://"), file)
        else:
            subprocess.run(["curl", "-sfL", "--connect-timeout", "20", "--max-time", "300", "--retry", "2", "-o", file, address], check=True)
        with open(file, "rb") as content:
            if hashlib.file_digest(content, "sha256").hexdigest() != checksum:
                raise RuntimeError(f"{address} has another checksum than Arch's list")
        return file

    try:
        with concurrent.futures.ThreadPoolExecutor(8) as pool:
            files = list(pool.map(fetch, packages))
        for file in files:
            subprocess.run(["tar", "-C", folder + "/new", "--exclude=.*", "-xf", file, "usr"], check=True, stderr=subprocess.DEVNULL)
        os.rename(folder + "/new/usr", folder + "/usr")
    except (subprocess.CalledProcessError, RuntimeError, OSError) as problem:
        print(f"      KDE's packages: {problem}")
        shutil.rmtree(folder, ignore_errors=True)
        return None
    shutil.rmtree(folder + "/new")
    return folder + "/usr"


def room_command(name, app, folder, components, network, over_usr):
    """bwrap: only the system's programs, the app and this room's own folders. No network but its own loopback."""
    script = os.path.dirname(folder) + "/claude"
    for made in ("home", "tmp", "run", "out"):
        os.makedirs(f"{folder}/{made}", exist_ok=True)
    os.chmod(folder + "/run", 0o700)
    # The numbers of real X servers stay out of reach.
    for number in range(31):
        with open(f"{folder}/tmp/.X{number}-lock", "w") as file:
            file.write(f"{1:10d}\n")
    command = [
        "bwrap", "--unshare-user", "--unshare-pid", "--unshare-ipc", "--die-with-parent", "--new-session", "--uid", "1000", "--gid", "1000",
        *(["--overlay-src", "/usr", "--overlay-src", over_usr, "--ro-overlay", "/usr"] if over_usr else ["--ro-bind", "/usr", "/usr"]),
        "--ro-bind", "/etc", "/etc", "--ro-bind", "/sys", "/sys",
        "--symlink", "usr/bin", "/bin", "--symlink", "usr/bin", "/sbin", "--symlink", "usr/lib", "/lib",
        "--symlink", "usr/lib", "/lib64", "--proc", "/proc", "--dev", "/dev",
        "--tmpfs", "/dev/shm", "--tmpfs", "/run", "--tmpfs", "/var",
        "--bind", folder + "/tmp", "/tmp", "--bind", folder + "/run", "/run/user/1000", "--bind", folder + "/home", "/home/baker",
        "--bind", components, "/home/baker/.local/share/ghostex/components",
        "--ro-bind", app, "/opt/ghostex", "--ro-bind", script, "/check/screens-check.py", "--ro-bind", script, "/check/bin/claude",
        "--ro-bind", os.path.dirname(folder) + "/xdg6.so", "/check/xdg6.so", "--bind", folder + "/out", "/check/out",
    ]
    # Of the devices only the graphics card: no keyboard, mouse, sound or /dev/uinput.
    for device in ["/dev/dri", *sorted(glob.glob("/dev/nvidia*"))]:
        if os.path.exists(device):
            command += ["--dev-bind", device, device]
    # The agents installed here would start, and one of them downloads itself anew.
    for agent in AGENTS:
        if os.path.exists("/usr/bin/" + agent):
            command += ["--ro-bind", os.path.dirname(folder) + "/nothing", os.path.realpath("/usr/bin/" + agent)]
    if network:
        command += ["--ro-bind", os.path.dirname(folder) + "/resolv.conf", os.path.realpath("/etc/resolv.conf")]
        command = ["pasta", "--config-net", "-t", "none", "-u", "none", "-T", "none", "-U", "none", "--no-map-gw", "--", *command]
    else:
        command.append("--unshare-net")
    environment = {
        "PATH": "/check/bin:/opt/ghostex/gxserver/bin:/usr/bin", "HOME": "/home/baker", "USER": "baker", "LANG": "C.UTF-8",
        "XDG_RUNTIME_DIR": "/run/user/1000", "BROWSER": "/usr/bin/true", "GHOSTEX_TELEMETRY_DISABLED": "1", "DO_NOT_TRACK": "1",
        "GHOSTEX_OWNER_KEYS_STORE": "file", "GHOSTEX_AGENT_SKILLS_REMOTE": "off",
    }
    return command + ["env", "-i", *(f"{key}={value}" for key, value in environment.items()),
                      "dbus-run-session", "--", "python3", "/check/screens-check.py", "--inside", name]


# In seconds. A room with everything in it takes 4 minutes where the computer has more to do.
TIME_FOR_A_ROOM = 600


def run_room(name, app, work, components, network=False, home=None, over_usr=""):
    folder, began, late = f"{work}/{name}", time.time(), ""
    os.makedirs(folder)
    if home:
        subprocess.run(["cp", "-a", "--reflink=auto", home, folder + "/home"], check=True)
    command = room_command(name, app, folder, components, network, over_usr)
    with open(folder + "/out/room.log", "w") as log:
        try:
            # An empty environment for bwrap and pasta themselves: the room can read theirs in /proc, and the caller's
            # holds session tokens and keys.
            subprocess.run(command, stdout=log, stderr=log, stdin=subprocess.DEVNULL, env={"PATH": "/usr/bin"},
                           timeout=400 if network else TIME_FOR_A_ROOM)
        except subprocess.TimeoutExpired:
            late = f"the room was not done after {round(time.time() - began)} s"
    try:
        with open(folder + "/out/result.json") as file:
            result = json.load(file)
    except (OSError, ValueError):
        with open(folder + "/out/room.log") as log:
            result = {"checks": [], "problem": late or "the room ended early: " + log.read()[-400:], "crashes": []}
        with contextlib.suppress(OSError, ValueError), open(folder + "/out/so-far.json") as file:
            result["checks"] = json.load(file)
    return {"layout": name, "seconds": round(time.time() - began), **result}


def main():
    args, layouts, out, fresh, given = sys.argv[1:], [], None, False, None
    while args:
        arg = args.pop(0)
        if arg == "--layout" and args and args[0] in LAYOUTS:
            layouts.append(args.pop(0))
        elif arg == "--out" and args:
            out = os.path.abspath(args.pop(0))
        elif arg == "--fresh":
            fresh = True
        elif not arg.startswith("-") and given is None:
            given = os.path.abspath(arg)
        else:
            given = None
            break
    if given is None:
        print(__doc__.replace("LAYOUTS", ", ".join(LAYOUTS)))
        return 2
    missing = [tool for tool in ("Hyprland", "sway", "foot", "Xwayland", "bwrap", "pasta", "grim", "cc", "dbus-run-session")
               if not shutil.which(tool)]
    if missing:
        raise NotRun("not installed here: " + ", ".join(missing))
    os.makedirs(CACHE, exist_ok=True)
    turn = open(CACHE + "/turn", "w")
    try:
        fcntl.flock(turn, fcntl.LOCK_EX | fcntl.LOCK_NB)
    except BlockingIOError:
        print("waiting for another run of this check to end")
        sys.stdout.flush()
        fcntl.flock(turn, fcntl.LOCK_EX)
    for left_over in glob.glob(CACHE + "/run-*"):
        shutil.rmtree(left_over, ignore_errors=True)
    began = time.time()
    work = tempfile.mkdtemp(prefix="run-", dir=CACHE)
    out = out or tempfile.mkdtemp(prefix="screens-check-")
    try:
        return check_app(given, layouts or list(LAYOUTS), work, out, fresh)
    finally:
        shutil.rmtree(work, ignore_errors=True)
        print(f"{round(time.time() - began)} s, pictures and logs in {out}")


def check_app(given, layouts, work, out, fresh):
    app = find_app(given, work)
    # Sway offers version 5 of a protocol that Hyprland asks for in version 6 and uses nothing new of.
    source = '#define _GNU_SOURCE\n#include <dlfcn.h>\nvoid *wlr_xdg_shell_create(void *d, unsigned v) {\n' \
             ' void *(*real)(void *, unsigned) = dlsym(RTLD_NEXT, "wlr_xdg_shell_create"); return real(d, 6); }\n'
    subprocess.run(["cc", "-shared", "-fPIC", "-x", "c", "-", "-o", work + "/xdg6.so"], input=source, text=True, check=True)
    with open(work + "/resolv.conf", "w") as file:
        file.write("nameserver 1.1.1.1\nnameserver 9.9.9.9\n")
    open(work + "/nothing", "w").close()
    shutil.copy(os.path.abspath(__file__), work + "/claude")
    os.chmod(work + "/claude", 0o755)
    components = CACHE + "/components"
    if fresh:
        shutil.rmtree(components, ignore_errors=True)
    os.makedirs(components, exist_ok=True)

    def report(result):
        name, said = result["layout"], verdict(result)
        with contextlib.suppress(OSError):
            shutil.copytree(f"{work}/{name}/out", f"{out}/{name}", dirs_exist_ok=True)
        for check in result["checks"]:
            print(f"{'PASS' if check['ok'] else 'FAIL'}  {name}: {check['what']}" + ("" if check["ok"] else f"  ({check['note']})"))
        for crash in result["crashes"]:
            print(f"{'STOPPED' if NO_GRAPHICS_MEMORY in crash else 'FAIL'}  {name}: Ghostex crashed  ({crash})")
        if result["problem"] or said == "STOPPED":
            print(f"STOPPED  {name}: after {len(result['checks'])} of {checks_in(name)} checks  ({result['problem'] or 'no reason given'})")
        sys.stdout.flush()
        return said

    kde = plasma() if any(LAYOUTS[name].get("kde") for name in layouts) else ""
    if kde is None:
        print("NOT COVERED: KDE, kwin_wayland and kscreen-doctor are not here and could not be fetched")
        layouts = [name for name in layouts if not LAYOUTS[name].get("kde")]
    if not layouts:
        raise NotRun("no layout is left")
    rooms_at_once()
    seeded = run_room("seed", app, work, components, network=True)
    said = report(seeded)
    if said != "PASS":
        print("NOT RUN: the made-up profile could not be set up")
        return 1 if said == "FAIL" else 2
    print(f"      the made-up profile took {seeded['seconds']} s")

    def play(names, at_once):
        with concurrent.futures.ThreadPoolExecutor(at_once) as pool:
            return list(pool.map(lambda name: run_room(name, app, work, components, False, f"{work}/seed/home",
                                                       kde if LAYOUTS[name].get("kde") else ""), names))

    at_once = min(len(layouts), rooms_at_once())
    print(f"      {len(layouts)} layouts, {at_once} at a time")
    sys.stdout.flush()
    results = play(layouts, at_once)
    # Another program took the graphics memory: that says nothing about Ghostex, so these get a second try alone.
    short = [result["layout"] for result in results if any(NO_GRAPHICS_MEMORY in crash for crash in result["crashes"])]
    for name in short:
        shutil.rmtree(f"{work}/{name}", ignore_errors=True)
    again = {result["layout"]: result for result in play(short, 1)}
    results = [again.get(result["layout"], result) for result in results]
    said = [report(result) for result in results]
    with open(out + "/result.json", "w") as file:
        json.dump(results, file, indent=1)
    print(f"      {sum(len(result['checks']) for result in results)} checks, "
          f"{sum(not check['ok'] for result in results for check in result['checks'])} failed")
    return 1 if "FAIL" in said else 2 if "STOPPED" in said else 0


if __name__ == "__main__":
    if os.path.basename(sys.argv[0]) == "claude":
        stand_in_claude()
    elif sys.argv[1:2] == ["--inside"]:
        inside(sys.argv[2])
    else:
        try:
            code = main()
        except Exception as problem:  # noqa: BLE001: whatever stops the check itself is not a fault of Ghostex
            print(f"NOT RUN: {problem if isinstance(problem, NotRun) else f'{type(problem).__name__}: {problem}'}")
            code = 2
        sys.exit(code)
