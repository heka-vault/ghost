"""HTTP adapter for the choices in coordinator/e2e.rs FixtureJev, guest only.

Since #263 a request outside the fixed paths needs Jev to accept a
partition and a procedure binding (`family`, `skill`, `slots`,
`partition`). The in-tree FixtureJev refuses those keys, which would
fail every such request offline for the rig's reason, not Ghost's. This
fixture accepts what Ghost proposes when the proposal is faithful by a
deterministic check, and answers `none` for a bare family question.
Offline runs therefore measure Ghost's own proposal; live runs measure
Jev's judgement of it.
"""

import json
import re
import ssl
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer


def ordered(words, parts):
    if not parts:
        return False
    rest = words
    for part in parts:
        _, found, rest = rest.partition(part)
        if not found or not part:
            return False
    return True


def procedure_choice(state):
    words = state.get("words", "")
    options = state.get("options")
    if not isinstance(options, list):
        return None
    for idx, opt in enumerate(options, 1):
        if not isinstance(opt, dict):
            continue
        skill = opt.get("skill") or ""
        operation = opt.get("operation") or ""
        if not skill or not operation or operation == "none":
            continue
        slots = opt.get("slots") or {}
        if all(v and v in words for v in slots.values()):
            return idx, operation
    return None


def choice(name):
    return {"type": "choice", "choice": name, "confidence": 0.99, "probabilities": {name: 0.99}}


# Cycle 4 asks its intent questions together; answer them as the in-tree
# stand-in does (coordinator/desk/intent/fixture.rs), never from scenario data.
INTENT_KEYS = {"intent", "then", "limit", "window", "app", "secondary"}
NOT_ADDRESSED = (
    "do not ", "don t ", "dont ", "never ", "no ", "if ", "he said ", "she said ",
    "i heard ", "i never ", "the words are ", "the phrase is ", "you said ", "someone said ",
)  # fmt: skip


def normal(text):
    """world::rank::normal: lower case, words of letters and digits, one space apart."""
    return " ".join(re.findall(r"[^\W_]+", (text or "").lower()))


def named(state, words, items, field):
    """The `number` of the first item whose name is heard whole in the words."""
    for item in state.get(items) or []:
        if not isinstance(item, dict) or not isinstance(item.get(field), str):
            continue
        name = normal(item[field])
        if name and f" {name} " in f" {words} " and item.get("number") is not None:
            return str(item["number"])
    return "none"


def addressed(raw):
    words = normal(raw)
    words = words.removeprefix("please ")
    if words.startswith("what does ") and words.endswith(" mean"):
        return False
    return not words.startswith(NOT_ADDRESSED) and not raw.lstrip().startswith(
        ('"', "\u201c", "\u2018", "'")
    )


def intent_answers(state, keys):
    raw = state.get("words", "")
    words = normal(raw)
    plans = state.get("plans") if isinstance(state.get("plans"), list) else []
    if not addressed(raw):
        kind = "none"
    elif plans and isinstance(plans[0], dict):
        kind = "plan"
    elif named(state, words, "candidates", "label") != "none":
        kind = "activate"
    elif words.startswith("close "):
        kind = "close"
    else:
        kind = "none"
    answers = {}
    for key in keys:
        if key in ("cut", "supported"):
            answers[key] = {"type": "noul", "noul": 0.05 if key == "cut" else 0.95}
            continue
        if key == "intent":
            name = kind
        elif key == "skill" and state.get("catalog") is True:
            purpose = (
                "read"
                if words.startswith(("what ", "read "))
                else "show"
                if "applications" in words or "apps" in words
                else "open"
            )
            name = next(
                (
                    str(p["number"])
                    for p in plans
                    if isinstance(p, dict)
                    and str(p.get("skill", "")).startswith(purpose)
                    and p.get("number") is not None
                ),
                "1",
            )
        elif key == "skill":
            name = "1" if plans and isinstance(plans[0], dict) else "none"
        elif key == "target":
            name = named(state, words, "candidates", "label")
            if name == "none":
                name = named(state, words, "candidates", "colour")
        elif key == "window":
            name = named(state, words, "windows", "title")
        elif key == "app":
            name = named(state, words, "apps", "name")
        elif key == "then" and "and close" in words:
            name = "close"
        elif key in ("secondary", "limit", "then"):
            name = "none"
        elif key == "risk":
            name = "ordinary"
        elif key == "complete":
            name = "finished"
        else:
            answers[key] = answer(key, state)
            continue
        answers[key] = choice(name)
    return answers


def target_number(state):
    """coordinator/e2e.rs fixture_target_number: one candidate the reference names."""
    reference = (state.get("reference") or "").strip()
    pointed, highlighted = state.get("pointed"), state.get("highlighted")
    hits = []
    for c in state.get("candidates") or []:
        number = c.get("number")
        label = (c.get("label") or "").strip()
        if reference == "this":
            hit = pointed == number
        elif reference == "that":
            hit = highlighted == number
        elif reference == "the other one":
            hit = highlighted is not None and highlighted != number
        else:
            hit = bool(reference) and label.lower() == reference.lower()
        if hit and number is not None:
            hits.append(number)
    return hits[0] if len(hits) == 1 else None


def answers(state, keys):
    """One request's answers: the intent batch as a whole, or each question alone."""
    if INTENT_KEYS & set(keys):
        return intent_answers(state, keys)
    return {k: answer(k, state) for k in keys}


def _normal(words):
    return " ".join(re.findall(r"[^\W_]+", words.lower()))


# The writing decision (crates/ghostd/src/desktop/coordinator/desk/control.rs,
# `fixture_answer`): what a confident engine says for the rig's fixture speech.
# Only an ordinary draft is ever asked; literal dictation is decided locally.
FINISH = {
    "stop dictating",
    "stop dictation",
    "done dictating",
    "end dictation",
    "end dictating",
    "finish dictation",
    "finish dictating",
    "stop writing",
    "done writing",
    "finish writing",
    "that s all",
    "thats all",
    "that is all",
    "i m done",
    "im done",
    "i am done",
    "i m finished",
    "i am finished",
    "finished",
    "done",
    "that s it",
    "we re done",
}
CANCEL = {
    "cancel dictation",
    "cancel dictating",
    "cancel the dictation",
    "cancel writing",
    "discard dictation",
    "canceled dictation",
    "cancelled dictation",
}
STOP = {"stop", "stop stop", "stop now", "cancel"}
VERBS = {
    "open",
    "save",
    "close",
    "send",
    "switch",
    "read",
    "undo",
    "scratch",
    "start",
    "show",
    "make",
    "quit",
    "delete",
    "select",
    "copy",
    "paste",
    "submit",
}
INTRO = (
    "going to write",
    "going to dictate",
    "want to write",
    "jot down for me",
    "words i say next",
    "what i want you to put",
    "let me dictate",
)


AFTER = ("now", "thanks", "thank you", "please", "here", "for now")


def _table(rest):
    for word in AFTER:
        cut = rest[: -len(word)].rstrip() if rest.endswith(word) else ""
        if cut and cut not in STOP:
            rest = cut
            break
    if rest in FINISH:
        return "finish"
    if rest in CANCEL:
        return "cancel"
    if rest in STOP:
        return "stop"
    return None


def writing(state):
    plain = _normal(state.get("words", ""))
    pause = state.get("pause_seconds")
    paused = isinstance(pause, (int, float)) and pause >= 0.6
    named = state.get("name_like_first") is True
    if state.get("quoted") is True or (state.get("continues_sentence") is True and not named):
        return "text"
    rest = plain
    first, _, tail = plain.partition(" ")
    if tail and (named or len(first) <= 6) and _table(tail):
        rest = tail
    found = _table(rest)
    if found:
        return found
    one = plain.split()
    if (
        paused
        and len(one) == 1
        and one[0].startswith("st")
        and len(one[0]) <= 7
        and any(c in one[0] for c in "oa")
        and one[0][-1] in "pn"
    ):
        return "stop"
    if paused and 0 < len(one) <= 8 and one[0] in VERBS:
        return "request"
    return "text"


def answer(key, state):
    words = state.get("words", "")
    if key == "writing":
        return choice(writing(state))
    if key == "passage":
        return choice("intro" if any(p in _normal(words) for p in INTRO) else "request")
    if key in INTENT_KEYS:
        return intent_answers(state, [key])[key]
    if key == "partition":
        if isinstance(state.get("options"), list):
            for idx, parts in enumerate(state["options"], 1):
                if isinstance(parts, list) and ordered(words, parts):
                    return choice(str(idx))
            return choice("none")
        return choice("match" if ordered(words, state.get("parts", [])) else "none")
    if key == "slots":
        values = state.get("slots", {}).values()
        return choice("match" if all(v and v in words for v in values) else "none")
    if key == "skill":
        if isinstance(state.get("options"), list):
            picked = procedure_choice(state)
            return choice(str(picked[0]) if picked else "none")
        return choice("match" if state.get("skill") else "none")
    if key == "family":
        picked = procedure_choice(state)
        if picked:
            return choice(picked[1])
        # A binding names its operation; a bare request is not classified offline.
        return choice(state.get("operation") or "none")
    if key in {"addressed", "supported", "cut", "present"}:
        return {"type": "noul", "noul": 0.05 if key == "cut" else 0.95}
    if key == "location":
        return {
            "type": "box",
            "confidence": 0.99,
            "box": {"left": 0.1, "top": 0.1, "right": 0.5, "bottom": 0.5},
        }
    if key == "target":
        number = target_number(state)
        name = "none" if number is None else str(number)
    else:
        literal = state.get("mode") == "literal" or words.lower().startswith("write this")
        name = {
            "mode": "literal" if literal else "command",
            "complete": "finished",
            "risk": "ordinary",
            "change": "stable",
            "effect": "observed",
            "icon": "search",
        }[key]
    return choice(name)


class Handler(BaseHTTPRequestHandler):
    def do_POST(self):
        if self.path != "/v1/systemone":
            return self.send_error(404)
        payload = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        state = json.loads(payload["state"][0])
        try:
            replies = answers(state, list(payload["questions"]))
        except KeyError:
            return self.send_error(400)
        time.sleep(0.09)
        print(
            "fixture Jev",
            *(f"{k}:{v.get('choice', v.get('noul'))}" for k, v in replies.items()),
            flush=True,
        )
        body = json.dumps({"answers": replies}).encode()
        self.send_response(200)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)


if __name__ == "__main__":
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    context.load_cert_chain("leaf.pem", "leaf.key")
    server = ThreadingHTTPServer(("127.0.0.1", 443), Handler)
    server.socket = context.wrap_socket(server.socket, server_side=True)
    server.serve_forever()
