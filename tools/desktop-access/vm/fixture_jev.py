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


def _item_names(item):
    if isinstance(item, str):
        return [item]
    if isinstance(item, dict):
        return [
            str(item[k])
            for k in ("name", "title", "label", "app", "app_id", "id")
            if isinstance(item.get(k), str) and item[k].strip()
        ]
    return []


def _one_based_match(items, words, reference="", *, fallback_focused=False, skip_number=None):
    if not isinstance(items, list) or not items:
        return "none"
    words_low = (words or "").lower()
    ref_low = (reference or "").strip().lower()
    hits = []
    for idx, item in enumerate(items, 1):
        if skip_number is not None and isinstance(item, dict) and item.get("number") == skip_number:
            continue
        names = [n.strip().lower() for n in _item_names(item) if n.strip()]
        if ref_low and any(n == ref_low for n in names):
            hits.append(idx)
            continue
        if words_low and any(n in words_low for n in names):
            hits.append(idx)
    if len(hits) == 1:
        return str(hits[0])
    if len(hits) > 1:
        return str(hits[0])
    if fallback_focused:
        for idx, item in enumerate(items, 1):
            if isinstance(item, dict) and item.get("focused"):
                return str(idx)
    return "none"


def _plan_choice(state):
    plans = state.get("plans")
    if not isinstance(plans, list) or not plans:
        return None
    words = state.get("words", "")
    for idx, plan in enumerate(plans, 1):
        if not isinstance(plan, dict):
            return idx
        slots = plan.get("slots")
        if isinstance(slots, dict) and slots:
            if all(v and str(v) in words for v in slots.values()):
                return idx
        else:
            return idx
    return None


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


WHO = (
    "i m going to ",
    "i am going to ",
    "i m gonna ",
    "i want to ",
    "i d like to ",
    "i ll ",
    "i need to ",
    "let me ",
    "let s ",
)
WHAT = ("write", "dictate", "type", "jot down", "put down", "take down")
PLAIN = (
    "take this down",
    "take a note",
    "start writing",
    "write what i say",
    "type what i say",
    "write down what i say",
)


def opening(words):
    """The opening of a draft (control.rs `fixture_opening`), without the name matcher."""
    plain = _normal(words)
    for lead in ("okay ", "ok ", "so ", "alright ", "right "):
        if plain.startswith(lead):
            plain = plain[len(lead) :]
            break
    if plain.startswith("ghost "):
        plain = plain[len("ghost ") :]
    announced = any(plain.startswith(who) and plain[len(who) :].startswith(WHAT) for who in WHO)
    if announced or plain.startswith(PLAIN):
        return "intro"
    return "talk" if plain.startswith("i ") else "request"


def answer(key, state):
    words = state.get("words", "")
    if key == "writing":
        return choice(writing(state))
    if key == "opening":
        return choice(opening(words))
    if key == "intent":
        return choice("plan" if _plan_choice(state) is not None else "none")
    if key == "then":
        return choice("none")
    if key == "limit":
        return choice("none")
    if key == "window":
        return choice(
            _one_based_match(
                state.get("windows"),
                words,
                state.get("reference", ""),
                fallback_focused=True,
            )
        )
    if key == "app":
        return choice(_one_based_match(state.get("apps"), words, state.get("reference", "")))
    if key == "secondary":
        primary = None
        ref_low = state.get("reference", "").strip().lower()
        for c in state.get("candidates") or []:
            if isinstance(c, dict) and str(c.get("label", "")).strip().lower() == ref_low:
                primary = c.get("number")
                break
        return choice(
            _one_based_match(
                state.get("candidates"),
                words,
                state.get("secondary_reference", ""),
                skip_number=primary,
            )
        )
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
        if isinstance(state.get("plans"), list):
            picked = _plan_choice(state)
            return choice(str(picked) if picked is not None else "none")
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
        reference = state.get("reference", "").strip().lower()
        number = next(
            (c["number"] for c in state.get("candidates", []) if c["label"].lower() == reference),
            0,
        )
        name = str(number)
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
            answers = {k: answer(k, state) for k in payload["questions"]}
        except KeyError:
            return self.send_error(400)
        time.sleep(0.09)
        print(
            "fixture Jev",
            *(f"{k}:{v.get('choice', v.get('noul'))}" for k, v in answers.items()),
            flush=True,
        )
        body = json.dumps({"answers": answers}).encode()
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
