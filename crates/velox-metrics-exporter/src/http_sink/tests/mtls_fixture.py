"""One local test authority, two TLS handshakes, no external network or saved keys."""
import http.server
import hashlib
import re
import json
import os
from pathlib import Path
import ssl
import subprocess
import tempfile


def openssl(*args):
    subprocess.run(["openssl", *args], check=True, stdout=subprocess.DEVNULL,
                   stderr=subprocess.PIPE, cwd=root, timeout=10)


def issue(name, usage):
    openssl("req", "-new", "-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:P-256",
            "-nodes", "-subj", f"/CN={name}", "-keyout", f"{name}.key", "-out", f"{name}.csr")
    ext = "basicConstraints=CA:FALSE\nkeyUsage=digitalSignature\nextendedKeyUsage=" + usage + "\n"
    if usage == "serverAuth":
        ext += "subjectAltName=IP:127.0.0.1\n"
    (root / "ext").write_text(ext)
    openssl("x509", "-req", "-days", "1", "-in", f"{name}.csr", "-extfile", "ext",
            "-CA", "ca.pem", "-CAkey", "ca.key", "-CAcreateserial", "-out", f"{name}.pem")


class Handler(http.server.BaseHTTPRequestHandler):
    def do_POST(self):
        assert self.path == "/v1/traces"
        assert self.connection.getpeercert()["subject"] == ((("commonName", "sender"),),)
        wire = self.rfile.read(int(self.headers["Content-Length"]))
        ident = self.headers["Idempotency-Key"]
        assert json.loads(wire)["resourceSpans"] and re.fullmatch("[0-9a-f]{64}", ident)
        saved = root / (ident + ".json")
        with saved.open("xb") as stream:
            stream.write(wire)
            stream.flush()
            os.fsync(stream.fileno())
        directory = os.open(root, os.O_RDONLY | os.O_DIRECTORY)
        try:
            os.fsync(directory)
        finally:
            os.close(directory)
        print(json.dumps([saved.name, hashlib.sha256(saved.read_bytes()).hexdigest()]), flush=True)
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", "2")
        self.end_headers()
        self.wfile.write(b"{}")
        self.server.accepted += 1

    def log_message(self, *_args):
        pass


os.umask(0o077)
with tempfile.TemporaryDirectory(prefix="velox-mtls-") as tmp:
    root = Path(tmp)
    openssl("req", "-x509", "-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:P-256",
            "-nodes", "-days", "1", "-subj", "/CN=test-fixture", "-keyout", "ca.key",
            "-addext", "basicConstraints=critical,CA:TRUE", "-out", "ca.pem")
    issue("listener", "serverAuth")
    issue("sender", "clientAuth")
    ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    ctx.load_cert_chain(root / "listener.pem", root / "listener.key")
    ctx.load_verify_locations(root / "ca.pem")
    ctx.verify_mode = ssl.CERT_REQUIRED
    with http.server.HTTPServer(("127.0.0.1", 0), Handler) as server:
        server.socket = ctx.wrap_socket(server.socket, server_side=True)
        server.accepted = 0
        server.timeout = 8
        print(json.dumps([str(root), f"https://127.0.0.1:{server.server_port}/v1/traces"]), flush=True)
        server.handle_request()
        assert server.accepted == 0
        server.handle_request()
        assert server.accepted == 1
