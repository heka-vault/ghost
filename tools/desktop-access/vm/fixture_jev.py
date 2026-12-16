"""HTTP adapter for the choices in coordinator/e2e.rs FixtureJev, guest only."""

import json
import ssl
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer


def answer(key, state):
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
        literal = state.get("words", "").lower().startswith("write this")
        name = {
            "mode": "literal" if literal else "command",
            "complete": "finished",
            "risk": "ordinary",
            "effect": "observed",
        }[key]
    return {"type": "choice", "choice": name, "confidence": 0.99, "probabilities": {name: 0.99}}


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
        print("fixture Jev", *answers, flush=True)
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
