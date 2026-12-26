"""Stands in for GitHub's release downloads on a disposable test machine.

  release-mirror.py CERT KEY VERSION FILE

Answers for github.com on port 443: the latest release is VERSION, and FILE is
its Linux installer, under its own name.
Every request is logged. A FILE that doesn't exist yet is a 404, as on GitHub.
"""
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import shutil
import ssl
import sys

cert, key, version, file = sys.argv[1], sys.argv[2], sys.argv[3], Path(sys.argv[4])
RELEASES = "/l1quid8/Apex-Deck/releases"


class Mirror(BaseHTTPRequestHandler):
    def do_GET(self):
        if self.path == f"{RELEASES}/latest":
            self.send_response(302)
            self.send_header("Location", f"https://github.com{RELEASES}/tag/v{version}")
            self.send_header("Content-Length", "0")
            self.end_headers()
        elif self.path == f"{RELEASES}/tag/v{version}":
            self.answer(b"")
        elif self.path == f"{RELEASES}/download/v{version}/{file.name}" and file.exists():
            self.send_response(200)
            self.send_header("Content-Length", str(file.stat().st_size))
            self.end_headers()
            if self.command == "GET":
                with file.open("rb") as stream:
                    shutil.copyfileobj(stream, self.wfile, 1 << 20)
        else:
            self.send_error(404)

    do_HEAD = do_GET

    def answer(self, body):
        self.send_response(200)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        if self.command == "GET":
            self.wfile.write(body)


server = ThreadingHTTPServer(("127.0.0.1", 443), Mirror)
context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
context.load_cert_chain(cert, key)
server.socket = context.wrap_socket(server.socket, server_side=True)
server.serve_forever()
