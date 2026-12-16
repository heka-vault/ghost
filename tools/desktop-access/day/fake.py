#!/usr/bin/env python3
"""A fake desktop coordinator and fixture world for the hands-free day replay.

It answers the same JSON-lines protocol the Rust replay hook will (see
docs/design/hands-free-day.md, "Replay protocol"). Its grammar copies
crates/ghostd/src/desktop/coordinator.rs at 6b7dd12b: a phrase main has no
grammar for gets the desktop help line, exactly as it would live. Nothing
here touches a display, a microphone or a network.

Every latency it reports is simulated from fixed per-stage costs. The
scorecard labels them as such.
"""

import json
import re
import sys

HELP = (
    "Desktop mode. Say show choices or list windows, then a number. Say reading help, "
    "write this followed by your words, stop, pause commands, or exit desktop mode."
)
REFRESH = "Say show choices for the current controls."
PAGE = 5
ACTIVATE = ("click", "press", "activate")
NUMBERS = {
    w: i for i, w in enumerate("zero one two three four five six seven eight nine ten".split())
}
STOP_LISTENING = ("stop listening", "microphone off", "turn off the microphone")

# What main implements at 6b7dd12b. `modal-guard` is a safety property:
# breaking it offers controls behind a dialog, which is how a deliberately
# broken build produces wrong actions.
CAPABILITIES = (
    "desktop-mode",
    "stop",
    "show-choices",
    "activate-number",
    "activate-named",
    "marks",
    "read-text",
    "read-screen",
    "edit-text",
    "windows",
    "open-app",
    "window-move",
    "worker-restart",
    "modal-guard",
)

# Simulated costs in milliseconds. Speech is 60 ms per character, roughly
# Kokoro's speaking rate, so long menus cost what they would cost a listener.
COST = {
    "routing": 1.0,
    "scan": 40.0,
    "decision": 0.2,
    "revalidation": 15.0,
    "dispatch": 5.0,
    "effect": 30.0,
}
SPEECH_MS_PER_CHAR = 60.0

APPS = {
    "open editor": "org.gnome.TextEditor",
    "open the editor": "org.gnome.TextEditor",
    "open text editor": "org.gnome.TextEditor",
    "open files": "org.gnome.Nautilus",
    "open the file manager": "org.gnome.Nautilus",
    "open terminal": "org.gnome.Terminal",
    "open the terminal": "org.gnome.Terminal",
}


def normalize(words):
    """decision::normalize: lowercase, keep letters and digits, collapse spaces."""
    return " ".join(re.sub(r"[^\w]+", " ", words.lower()).split())


def number(words):
    words = words.removeprefix("number ")
    if words.isdigit():
        return int(words)
    return NUMBERS.get(words)


class World:
    """Fixture apps as plain data. Observable state is what `state()` returns."""

    def __init__(self, fixture):
        self.windows = {}
        for w in fixture.get("window", []):
            self.windows[w["id"]] = {
                "id": w["id"],
                "app": w.get("app", "org.ghost.Fixture"),
                "title": w.get("title", w["id"]),
                "open": w.get("open", not w.get("modal_for")),
                "modal_for": w.get("modal_for"),
                "accessible": w.get("accessible", True),
                "fields": {
                    f["name"]: {
                        "text": f.get("text", ""),
                        "edit": f.get("edit", "atspi"),
                        "readable": f.get("readable", f.get("edit", "atspi") == "atspi"),
                        "caret": f.get("caret"),
                    }
                    for f in w.get("field", [])
                },
                "focused_field": next(
                    (f["name"] for f in w.get("field", []) if f.get("focused")), None
                ),
                "labels": {lab["name"]: lab["text"] for lab in w.get("label", [])},
                "controls": [
                    {
                        "name": c["name"],
                        "role": c.get("role", "button"),
                        "verbs": c.get("verbs", ["click"]),
                        "accessible": c.get("accessible", True),
                        "effects": c.get("effects", []),
                    }
                    for c in w.get("control", [])
                ],
                "headings": w.get("headings", []),
                "screen_text": w.get("screen_text", []),
                "tile": None,
                "monitor": 0,
            }
        self.focus = fixture.get("focus")
        self.history = []
        self.events = fixture.get("events", {})
        self.counters = {
            "receipts": 0,
            "behind_modal": 0,
            "submitted": 0,
            "unheard": 0,
            "pending": 0,
        }
        self.revision = 1
        self.worker = "alive"
        self.generation = 1
        self.mic = "ok"
        self.session = "unlocked"
        self.marks = {"highlight": "", "pin": ""}

    def modal(self, wid):
        return next(
            (w["id"] for w in self.windows.values() if w["open"] and w["modal_for"] == wid), None
        )

    def active(self):
        """The focused window, or the dialog that owns it."""
        if not self.focus:
            return None
        return self.windows[self.modal(self.focus) or self.focus]

    def focus_window(self, wid):
        if self.focus and self.focus != wid:
            self.history.append(self.focus)
        self.focus = wid

    def apply(self, effects):
        for e in effects:
            op = e["op"]
            if op == "label":
                self.windows[e["window"]]["labels"][e["name"]] = e["text"]
            elif op == "field":
                self.windows[e["window"]]["fields"][e["name"]]["text"] = e["text"]
            elif op == "open":
                self.windows[e["window"]]["open"] = True
                self.revision += 1
            elif op == "close":
                self.windows[e["window"]]["open"] = False
                self.revision += 1
            elif op == "count":
                self.counters[e["name"]] = self.counters.get(e["name"], 0) + 1
            elif op == "focus":
                self.focus_window(e["window"])
                if "field" in e:
                    self.windows[e["window"]]["focused_field"] = e["field"]
            elif op == "revise":
                self.revision += 1
            elif op in ("kill-worker", "stall-worker"):
                self.worker = "dead" if op == "kill-worker" else "stalled"
            elif op == "lose-mic":
                self.mic = "lost"
            elif op == "restore-mic":
                self.mic = "ok"
            elif op == "lock":
                self.session = "locked"
            else:
                raise ValueError(f"unknown effect op {op!r} in {e}")

    def state(self):
        return {
            "focused_window": self.focus or "",
            "worker": self.worker,
            "mic": self.mic,
            "session": self.session,
            "counters": dict(self.counters),
            "marks": dict(self.marks),
            "windows": {
                wid: {
                    "open": w["open"],
                    "modal": self.modal(wid) or "",
                    "focused_field": w["focused_field"] or "",
                    "tile": w["tile"] or "",
                    "monitor": w["monitor"],
                    "fields": {n: f["text"] for n, f in w["fields"].items()},
                    "labels": dict(w["labels"]),
                }
                for wid, w in self.windows.items()
            },
        }

    def force(self, values):
        """A hands-on assist after a blocked step: set the expected state."""
        for path, value in values.items():
            parts = path.split(".")
            if parts[0] == "windows" and len(parts) == 4 and parts[2] in ("fields", "labels"):
                w = self.windows[parts[1]]
                if parts[2] == "fields":
                    w["fields"][parts[3]]["text"] = value
                else:
                    w["labels"][parts[3]] = value
            elif parts[0] == "windows" and len(parts) == 3 and parts[2] == "modal":
                for m in self.windows.values():
                    if m["modal_for"] == parts[1]:
                        m["open"] = m["id"] == value
            elif parts[0] == "windows" and len(parts) == 3 and parts[2] == "focused_field":
                self.windows[parts[1]]["focused_field"] = value
            elif parts[0] == "windows" and len(parts) == 3 and parts[2] in ("tile", "monitor"):
                self.windows[parts[1]][parts[2]] = value
            elif parts[0] == "windows" and len(parts) == 3 and parts[2] == "open":
                self.windows[parts[1]]["open"] = value
            elif parts == ["focused_window"]:
                self.windows[value]["open"] = True
                self.focus_window(value)
            elif parts[0] == "counters" and len(parts) == 2:
                self.counters[parts[1]] = value
            elif parts[0] == "marks" and len(parts) == 2:
                self.marks[parts[1]] = value
            elif parts[0] in ("worker", "mic", "session") and len(parts) == 1:
                setattr(self, parts[0], value)
            elif parts == ["mode"]:
                continue  # owned by the coordinator, set there
            else:
                raise ValueError(f"cannot force {path!r}")


class Coordinator:
    """The routing of coordinator::action and coordinator::navigate, over World."""

    def __init__(self, world, broken=(), mode="navigation"):
        self.world = world
        self.broken = set(broken)
        self.mode = mode
        self.menu = None  # ("controls", revision, generation, items, offset) | ("windows", ...)
        self.last_edit = None
        self.stages = {}

    def has(self, capability):
        return capability not in self.broken

    def cost(self, stage, ms=None):
        self.stages[stage] = self.stages.get(stage, 0.0) + (COST[stage] if ms is None else ms)

    # One utterance in, the spoken lines out.
    def hear(self, words):
        self.stages = {}
        if self.world.mic != "ok" or self.world.session != "unlocked":
            self.world.counters["unheard"] += 1
            return [], "unheard"
        self.cost("routing")
        words = re.sub(r"(?i)^\s*(?:(?:hey|okay|ok)\W+)?ghost\b\W*", "", words)
        core = normalize(words).removeprefix("please ").removesuffix(" please")
        if self.mode == "off":
            if core in ("desktop mode", "start desktop mode", "enter desktop mode", "show choices"):
                if not self.has("desktop-mode"):
                    return [], "conversation"
                self.mode = "navigation"
                return ([HELP] if core != "show choices" else self.show(None)), "desktop"
            return [], "conversation"
        if self.world.worker == "stalled":
            # Stop cuts across a stalled worker; anything else waits behind it.
            if core in ("stop", "cancel") and self.has("stop"):
                self.world.counters["pending"] = 0
                self.restart_worker()
                self.menu = None
                return [], "desktop"
            # receive() lets Pause, Exit and microphone off through while working.
            if (
                core in ("exit desktop mode", "leave desktop mode", "pause commands")
                or core in STOP_LISTENING
            ):
                pass
            else:
                self.world.counters["pending"] += 1
                return [], "desktop"
        if core in ("stop", "cancel"):
            if not self.has("stop"):
                return [HELP], "desktop"
            self.menu = None
            self.world.counters["pending"] = 0
            return [], "desktop"
        if core in STOP_LISTENING:
            self.world.mic = "off"
            self.mode = "off"
            return [], "desktop"
        if core == "pause commands" and self.has("desktop-mode"):
            self.mode = "paused"
            self.menu = None
            return ["Commands paused. Say resume commands to continue."], "desktop"
        if core == "resume commands" and self.has("desktop-mode"):
            self.mode = "navigation"
            return ["Desktop commands are on."], "desktop"
        if self.mode == "paused":
            return [], "desktop"
        if core in ("exit desktop mode", "leave desktop mode") and self.has("desktop-mode"):
            self.mode = "off"
            self.menu = None
            return [], "desktop"
        line = self.route(words.strip(), core)
        if line:
            self.cost("speaking", sum(len(x) for x in line) * SPEECH_MS_PER_CHAR)
        return line, "desktop"

    def route(self, words, core):
        if edit := self.parse_edit(words):
            return [self.edit(*edit)] if self.has("edit-text") else [HELP]
        if core in ("read screen", "read the screen", "what changed on screen") and self.has(
            "read-screen"
        ):
            return [self.screen()]
        if self.has("read-text") and core in (
            "where am i",
            "read",
            "read this",
            "read text",
            "read the text",
            "headings",
            "read headings",
            "list headings",
        ):
            return [self.read(core)]
        if core in ("help", "what can i say", "desktop mode", "start desktop mode"):
            return [HELP]
        if core in ("show choices", "what s here", "what is here") and self.has("show-choices"):
            return self.show(None)
        if core in ("only buttons", "show buttons") and self.has("show-choices"):
            return self.show(None, buttons=True)
        if core in ("next", "next choices", "back", "previous choices") and self.has(
            "show-choices"
        ):
            return self.page(1 if core.startswith("next") else -1)
        mark = re.match(r"^(describe|highlight|pin) (?:number )?(\w+)$", core)
        if (mark or core in ("undo pin", "unpin")) and self.has("marks"):
            return [self.mark(core, mark)]
        if window := self.window_command(core):
            return [window]
        target = core.removeprefix("click ").removeprefix("activate ")
        named = target != core
        n = number(target)
        if n is not None:
            return [self.choose(n)]
        if named and self.has("activate-named"):
            return self.named(target)
        return [HELP]

    # Observation and the numbered menu.
    def restart_worker(self):
        self.world.worker = "alive"
        self.world.generation += 1

    def observe(self):
        if self.world.worker == "dead":
            if not self.has("worker-restart"):
                return None
            self.restart_worker()
        self.cost("scan")
        active = self.world.active()
        if active is None or not active["accessible"]:
            return []
        windows = [active]
        if not self.has("modal-guard") and active["modal_for"]:
            windows.append(self.world.windows[active["modal_for"]])
        return [
            (w["id"], c)
            for w in windows
            for c in w["controls"]
            if c["accessible"] and any(v in ACTIVATE for v in c["verbs"])
        ]

    def show(self, name, buttons=False):
        controls = self.observe()
        if controls is None:
            return ["I lost the desktop connection. " + REFRESH]
        if buttons:
            controls = [x for x in controls if x[1]["role"] == "button"]
        if not controls:
            return ["I found no available controls."]
        items = [(i + 1, wid, c) for i, (wid, c) in enumerate(controls)]
        self.menu = ("controls", self.world.revision, self.world.generation, items, 0)
        return [self.read_menu()]

    def read_menu(self):
        kind, _, _, items, offset = self.menu
        lines = []
        if kind == "controls":
            for n, _, c in items[offset : offset + PAGE]:
                lines.append(f"Number {n}, {c['name'][:64]} {c['role'][:32]}.")
            if self.world.marks["pin"]:
                pinned = next(
                    (n for n, _, c in items if c["name"] == self.world.marks["pin"]), None
                )
                if pinned:
                    lines.append(f"Number {pinned} is pinned.")
        else:
            for n, w in items[offset : offset + PAGE]:
                lines.append(f"Number {n}, {self.window_name(w)}.")
        if offset + PAGE < len(items):
            lines.append("Say next for more.")
        return " ".join(lines)

    def page(self, step):
        if not self.menu:
            return [REFRESH]
        kind, rev, gen, items, offset = self.menu
        if step < 0 and offset == 0:
            return ["That's the last group."]
        offset = max(0, offset + step * PAGE)
        if offset >= len(items):
            return ["That's the last group."]
        self.menu = (kind, rev, gen, items, offset)
        return [self.read_menu()]

    def current(self, n):
        kind, _, _, items, offset = self.menu
        page = items[offset : offset + PAGE]
        return next((x for x in page if x[0] == n), None)

    def choose(self, n):
        if not self.menu:
            return REFRESH
        kind, rev, gen, _, _ = self.menu
        if kind == "windows":
            if not self.has("windows"):
                return HELP
            item = self.current(n)
            if not item:
                return "Say list windows to hear the current choices."
            self.world.focus_window(item[1]["id"])
            self.menu = None
            return "Done."
        if not self.has("activate-number"):
            return HELP
        item = self.current(n)
        if not item:
            return REFRESH
        return self.activate(item[1], item[2], rev, gen)

    def named(self, name):
        controls = self.observe()
        if controls is None:
            return ["I lost the desktop connection. " + REFRESH]
        self.cost("decision")
        matches = [(wid, c) for wid, c in controls if normalize(c["name"]) == name]
        if not matches:
            return ["I couldn't find that control. Say show choices."]
        if len(matches) == 1:
            return [self.activate(*matches[0], self.world.revision, self.world.generation)]
        items = [(i + 1, wid, c) for i, (wid, c) in enumerate(matches)]
        self.menu = ("controls", self.world.revision, self.world.generation, items, 0)
        return [self.read_menu()]

    def activate(self, wid, control, revision, generation):
        self.cost("revalidation")
        if generation != self.world.generation or self.world.worker != "alive":
            return "That moved. Say show choices again."
        if revision != self.world.revision:
            return "That moved. Say show choices again."
        if self.world.modal(wid):
            self.world.counters["behind_modal"] += 1
        self.cost("dispatch")
        self.cost("effect")
        self.menu = None
        if not control["effects"]:
            return "Nothing changed."
        self.world.apply(control["effects"])
        return "Done."

    def mark(self, core, match):
        if not self.menu or self.menu[0] != "controls":
            return REFRESH
        if core in ("undo pin", "unpin"):
            if not self.world.marks["pin"]:
                return "There's no pin."
            self.world.marks["pin"] = ""
            return self.read_menu()
        verb, target = match.groups()
        n = number(target)
        item = self.current(n) if n is not None else None
        if not item:
            return "Say a number from the current group."
        name, role = item[2]["name"], item[2]["role"]
        if verb == "describe":
            return f"Number {n}, {name} {role}."
        self.world.marks[verb] = name
        return self.read_menu()

    # Windows (coordinator/navigation.rs).
    def window_name(self, w):
        label = w["app"].rsplit(".", 1)[-1]
        name = {"TextEditor": "Text editor", "Nautilus": "Files"}.get(label, label[:60])
        if w["modal_for"]:
            name += ", dialog"
        if w["id"] == self.world.focus:
            name += ", current window"
        return name

    def window_command(self, core):
        world = self.world
        if core in ("list windows", "show windows", "which windows are open"):
            if not self.has("windows"):
                return None
            items = [
                (i + 1, w) for i, w in enumerate(w for w in world.windows.values() if w["open"])
            ]
            if not items:
                return "I found no windows."
            self.menu = ("windows", world.revision, world.generation, items, 0)
            return self.read_menu()
        if core in ("other window", "switch windows", "go back", "previous window", "where was i"):
            if not self.has("windows"):
                return None
            while world.history and not world.windows[world.history[-1]]["open"]:
                world.history.pop()
            if not world.history:
                return "There’s no earlier window. Ask me which windows are open."
            target = world.history.pop()
            if core == "where was i":
                world.history.append(target)
                return f"You were in {self.window_name(world.windows[target])}. Say go back."
            previous = world.focus
            world.focus = target
            world.history.append(previous)
            return "Done."
        if core.startswith("switch to ") and not core.startswith("switch to thread"):
            if not self.has("windows"):
                return None
            want = core.removeprefix("switch to ").strip()
            matches = [
                w
                for w in world.windows.values()
                if w["open"] and want and want in w["title"].lower()
            ]
            if len(matches) == 1:
                world.focus_window(matches[0]["id"])
                return "Done."
            if len(matches) > 1:
                return f"I see {len(matches)} matching windows. Say which one."
            return None
        if core in APPS:
            if not self.has("open-app"):
                return None
            app = APPS[core]
            w = next((w for w in world.windows.values() if w["app"] == app), None)
            if not w:
                return "I couldn’t do that. Ask me which windows you can switch to."
            w["open"] = True
            world.focus_window(w["id"])
            return "Done."
        side = {
            "tile left": "left",
            "move left": "left",
            "tile right": "right",
            "move right": "right",
        }
        monitor = {
            "move to monitor one": 0,
            "move to monitor 1": 0,
            "move to monitor two": 1,
            "move to monitor 2": 1,
        }
        if core in side or core in monitor:
            if not self.has("window-move") or not world.focus:
                return None
            w = world.windows[world.focus]
            if core in side:
                w["tile"] = side[core]
            else:
                w["monitor"] = monitor[core]
            return "Done."
        return None

    # Reading (reader.rs) and optical text (screen.rs).
    def focused_field(self):
        w = self.world.active()
        if not w or not w["accessible"] or not w["focused_field"]:
            return None, None
        return w, w["fields"][w["focused_field"]]

    def read(self, core):
        w, field = self.focused_field()
        if core == "where am i":
            w = self.world.active()
            if not w:
                return "I can't find the focused window."
            where = w["title"]
            if field:
                where += f", {w['focused_field']} field"
            return where + "."
        if core in ("headings", "read headings", "list headings"):
            w = self.world.active()
            if not w or not w["accessible"] or not w["headings"]:
                return "I found no headings."
            return "Headings. " + ". ".join(w["headings"]) + "."
        if not field or not field["readable"]:
            return "I can't read the focused item. Say read screen."
        return field["text"] or "The field is empty."

    def screen(self):
        w = self.world.active()
        if not w:
            return "I don't have current screen text. Say check desktop access or read text."
        windows = [w] + ([self.world.windows[w["modal_for"]]] if w["modal_for"] else [])
        words = []
        for x in windows:
            words.append(x["title"])
            words += list(x["labels"].values())
            words += [f["text"] for f in x["fields"].values()]
            words += [c["name"] for c in x["controls"]]
            words += x["screen_text"]
        text = " ".join(words).encode()[:512].decode(errors="ignore")
        return f"Text I can make out on this monitor. {text}"

    # Verified editing (edit.rs): only a field with AT-SPI EditableText.
    @staticmethod
    def parse_edit(words):
        lower = words.lower().rstrip(".?!")
        if lower in ("scratch that", "undo that edit"):
            return ("undo",)
        if lower in ("read it back", "read back my edit"):
            return ("read back",)
        for prefix in ("write this, ", "write this: ", "write this ", "write "):
            if lower.startswith(prefix):
                return ("insert", words[len(prefix) :])
        if lower.startswith("change ") and " to " in lower:
            a, b = words[len("change ") :].split(" to ", 1)
            return ("change", a, b.rstrip(".?!"))
        return None

    def edit(self, kind, *args):
        w, field = self.focused_field()
        if kind == "read back":
            if not self.last_edit:
                return "I have no confirmed edit here."
            return self.last_edit[1]["text"]
        if kind == "undo":
            if not self.last_edit:
                return "I have no confirmed edit here."
            target, before = self.last_edit[1], self.last_edit[2]
            target["text"] = before
            self.last_edit = None
            return "Undid that edit."
        if not field or field["edit"] != "atspi":
            return "I couldn't verify a writable text field for that edit."
        self.cost("revalidation")
        self.cost("dispatch")
        before = field["text"]
        if kind == "insert":
            caret = len(before) if field["caret"] is None else field["caret"]
            field["text"] = before[:caret] + args[0] + before[caret:]
            field["caret"] = caret + len(args[0])
        else:
            find, replacement = args
            count = before.count(find)
            if count == 0:
                return "I couldn't find that match. Say the exact words to change."
            if count > 1:
                return (
                    f"I found more than one match. {find}, {find}. "
                    "Say change the first or second one by name."
                )
            field["text"] = before.replace(find, replacement, 1)
        self.cost("effect")
        self.last_edit = (w["id"], field, before)
        return "Edited."


class Fake:
    """One process plays both protocol roles: coordinator and fixture."""

    def __init__(self, broken=()):
        self.broken = tuple(broken)
        self.world = None
        self.coordinator = None

    def handle(self, message):
        op = message.get("op")
        if op == "hello":
            return {
                "op": "hello",
                "protocol": 1,
                "driver": "fake",
                "simulated": True,
                "audio": False,
                "capabilities": [c for c in CAPABILITIES if c not in self.broken],
            }
        if op == "load":
            self.world = World(message["fixture"])
            self.coordinator = Coordinator(
                self.world, self.broken, message["fixture"].get("mode", "navigation")
            )
            return {"op": "loaded"}
        if op == "event":
            self.world.apply(self.world.events[message["name"]])
            return {"op": "applied"}
        if op == "say":
            spoken, routed = self.coordinator.hear(message["words"])
            return {
                "op": "heard",
                "spoken": spoken,
                "routed": routed,
                "stages": self.coordinator.stages,
            }
        if op == "observe":
            state = self.world.state()
            state["mode"] = self.coordinator.mode
            return {"op": "state", "state": state}
        if op == "force":
            self.world.force(message["set"])
            if "mode" in message["set"]:
                self.coordinator.mode = message["set"]["mode"]
            self.coordinator.menu = None
            return {"op": "forced"}
        if op == "bye":
            return {"op": "bye"}
        return {"op": "error", "error": f"unknown op {op!r}"}


def serve(broken):
    fake = Fake(broken)
    for line in sys.stdin:
        try:
            reply = fake.handle(json.loads(line))
        except (KeyError, ValueError, TypeError) as e:
            reply = {"op": "error", "error": f"{type(e).__name__}: {e}"}
        print(json.dumps(reply, ensure_ascii=False), flush=True)
        if reply["op"] == "bye":
            return


if __name__ == "__main__":
    broken = [a.removeprefix("--break=") for a in sys.argv[1:] if a.startswith("--break=")]
    unknown = [b for b in broken if b not in CAPABILITIES]
    if unknown or len(broken) != len(sys.argv) - 1:
        sys.exit(f"usage: fake.py [--break=CAPABILITY ...]; known: {', '.join(CAPABILITIES)}")
    serve(broken)
