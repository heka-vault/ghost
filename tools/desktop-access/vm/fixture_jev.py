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
import ssl
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer


def ordered(words, parts):
    rest = words
    for part in parts:
        _, found, rest = rest.partition(part)
        if not found or not part:
            return False
    return True


def choice(name):
    return {"type": "choice", "choice": name, "confidence": 0.99, "probabilities": {name: 0.99}}


def answer(key, state):
    words = state.get("words", "")
    if key == "partition":
        return choice("match" if ordered(words, state.get("parts", [])) else "none")
    if key == "slots":
        values = state.get("slots", {}).values()
        return choice("match" if all(v and v in words for v in values) else "none")
    if key == "skill":
        return choice("match" if state.get("skill") else "none")
    if key == "family":
        # A binding names its operation; a bare request is not classified offline.
        return choice(state.get("operation") or "none")
    if key in {"addressed", "supported", "cut"}:
        return {"type": "noul", "noul": 0.05 if key == "cut" else 0.95}
    if key == "target":
        reference = state.get("reference", "").strip().lower()
        number = next(
            (c["number"] for c in state.get("candidates", []) if c["label"].lower() == reference),
            0,
        )
        name = str(number)
    else:
        literal = words.lower().startswith("write this")
        name = {
            "mode": "literal" if literal else "command",
            "complete": "finished",
            "risk": "ordinary",
            "effect": "observed",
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
