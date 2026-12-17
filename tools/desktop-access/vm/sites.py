"""Stand-in web pages for the real-install checks, guest only, on a loopback address.

`search.test` answers a search with a page titled by the words; `shoeshop.test`
is the site a person asks for by name. Each request is logged as the host
and path the browser asked for, nothing else.
"""

import html
import ssl
import sys
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import parse_qs, urlsplit


def page(host, path):
    """The title and body of the stand-in page for this host and path."""
    if host.startswith("search.test"):
        words = parse_qs(urlsplit(path).query).get("q", [""])[0]
        return f"{words} - Local search", f"Results for {words}: Walking shoes, Running shoes."
    if host.startswith("shoeshop.test"):
        return "Shoeshop - shoes for walking", "Shoeshop. New shoes every week."
    return "Not here", "Nothing at this address."


class Handler(BaseHTTPRequestHandler):
    def do_GET(self):
        host = self.headers.get("Host", "")
        title, text = page(host, self.path)
        body = (
            f"<!doctype html><title>{html.escape(title)}</title>"
            f"<h1>{html.escape(title)}</h1><p>{html.escape(text)}</p>"
        ).encode()
        with open(sys.argv[1], "a") as log:
            print(f"{host} {self.path}", file=log, flush=True)
        self.send_response(200)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *args):
        pass


if __name__ == "__main__":
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    context.load_cert_chain("site.pem", "site.key")
    server = ThreadingHTTPServer(("127.0.0.2", 443), Handler)
    server.socket = context.wrap_socket(server.socket, server_side=True)
    server.serve_forever()
