"""Isolated end-to-end HTTP tests for the Rust panel fixture at a temporary HTTPS origin."""

import argparse
import http.client
import http.server
import json
import os
import select
import ssl
import subprocess
import tempfile
import threading
import time
import urllib.parse
from pathlib import Path

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("test", type=Path, help="horizon-server Rust library test executable")
if not __debug__:
    parser.error("Run without -O or PYTHONOPTIMIZE to keep the assertions enabled.")
test = parser.parse_args().test.resolve(strict=True)
os.umask(0o077)
with tempfile.TemporaryDirectory(prefix="panel2641-") as temp:
    base = Path(temp)
    config = base / "local.cnf"
    config.write_text("""[req]
prompt = no
distinguished_name = dn
x509_extensions = extensions
[dn]
CN = localhost
[extensions]
subjectAltName=DNS:localhost,IP:127.0.0.1
basicConstraints=critical,CA:TRUE
subjectKeyIdentifier=hash
authorityKeyIdentifier=keyid:always
keyUsage=critical,digitalSignature,keyCertSign,keyEncipherment
extendedKeyUsage=serverAuth
""")
    subprocess.run(
        [
            "/usr/bin/openssl",
            "req",
            "-x509",
            "-newkey",
            "rsa:2048",
            "-nodes",
            "-sha256",
            "-days",
            "1",
            "-config",
            config,
            "-keyout",
            "local.key",
            "-out",
            "local.crt",
        ],
        cwd=base,
        check=True,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
    )
    serverctx = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    serverctx.load_cert_chain(str(base / "local.crt"), str(base / "local.key"))
    clientctx = ssl.create_default_context(cafile=str(base / "local.crt"))

    class Proxy(http.server.BaseHTTPRequestHandler):
        def log_message(self, *args):
            pass

        def handle_request(self):
            body = self.rfile.read(int(self.headers.get("Content-Length", 0)))
            con = http.client.HTTPConnection("127.0.0.1", fixture["port"], timeout=10)
            try:
                con.request(self.command, self.path, body=body, headers=dict(self.headers))
                reply = con.getresponse()
                data = reply.read()
                self.send_response(reply.status)
                for k, v in reply.getheaders():
                    if k.lower() not in {
                        "transfer-encoding",
                        "connection",
                        "content-length",
                        "date",
                        "server",
                    }:
                        self.send_header(k, v)
                self.send_header("Content-Length", str(len(data)))
                self.end_headers()
                self.wfile.write(data)
            finally:
                con.close()

        do_GET = do_POST = handle_request

    with http.server.HTTPServer(("127.0.0.1", 0), Proxy) as proxy:
        proxy.socket = serverctx.wrap_socket(proxy.socket, server_side=True)
        origin = "https://127.0.0.1:" + str(proxy.server_port)
        env = {
            k: str(base / k)
            for k in (
                "HORIZON_HOME",
                "HORIZON_LAUNCHER_HOME",
                "HORIZON_PROFILE",
                "HORIZON_INSTANCE_ROOT",
                "HORIZON_LAUNCHER_TRASH",
                "HORIZON_LAUNCHER_CLIPBOARD",
                "HORIZON_LAUNCHER_DESKTOP",
                "XDG_DATA_HOME",
                "XDG_CONFIG_HOME",
            )
        }
        env.update(
            HOME=str(base),
            HORIZON_TEST_PANEL_ORIGIN=origin,
            TMPDIR=str(base),
            HORIZON_NO_AUDIO="1",
            PATH="/usr/bin:/bin:/usr/sbin:/sbin",
            HORIZON_LAUNCHER_NO_SELF_UPDATE="1",
        )
        child = subprocess.Popen(
            [test, "--exact", "panel::tests::isolated_browser_fixture", "--ignored", "--nocapture"],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            cwd=base,
            env=env,
        )
        worker = None
        try:
            deadline = time.monotonic() + 35
            data = b""
            while b"PANEL_FIXTURE " not in data or not data.split(b"PANEL_FIXTURE ")[-1].count(b"\n"):
                left = max(0, deadline - time.monotonic())
                if not select.select([child.stdout], [], [], left)[0]:
                    raise RuntimeError("panel fixture timeout")
                piece = os.read(child.stdout.fileno(), 4096)
                if not piece:
                    raise RuntimeError("fixture did not start")
                data += piece
                assert len(data) < 65536
            fixture = json.loads(data.split(b"PANEL_FIXTURE ")[1].splitlines()[0])
            worker = threading.Thread(target=proxy.serve_forever, daemon=True)
            worker.start()

            def query(path, status, body=None, cookie=None, scope=None):
                conn = http.client.HTTPSConnection(
                    "127.0.0.1", proxy.server_port, context=clientctx, timeout=10
                )
                try:
                    h = {}
                    if body is not None:
                        h.update(
                            {
                                "Content-Type": "application/json",
                                "Origin": scope or origin,
                                "X-Horizon": "1",
                            }
                        )
                    if cookie:
                        h["Cookie"] = cookie
                    conn.request(
                        "GET" if body is None else "POST",
                        path,
                        body=json.dumps(body) if body is not None else None,
                        headers=h,
                    )
                    response = conn.getresponse()
                    data = response.read()
                    assert response.status == status, (path, response.status, status)
                    assert fixture["key"].encode() not in data
                    return response
                finally:
                    conn.close()

            query("/api/v1/status", 401)
            query("/login", 403, {"key": "incorrect"})
            query("/login", 403, {"key": fixture["key"]}, scope="https://other.example.test")
            login = query("/login", 200, {"key": fixture["key"]})
            issued = login.getheader("Set-Cookie")
            assert all(
                part in issued
                for part in (
                    "__Host-horizon_panel=",
                    "HttpOnly",
                    "Secure",
                    "SameSite=Strict",
                    "Path=/",
                    "Max-Age=43200",
                )
            )
            assert login.getheader("Cache-Control") == "no-store"
            cookie = issued.split(";")[0]
            query("/api/v1/status", 200, cookie=cookie)
            # An authenticated request reaches the controller, which reports no game process.
            query("/api/v1/panel/plugins", 401)
            query("/api/v1/panel/plugins", 409, cookie=cookie)
            query("/logout", 403, {}, cookie, scope="https://other.example.test")
            query("/api/v1/status", 200, cookie=cookie)
            ended = query("/logout", 200, {}, cookie)
            assert "Max-Age=0" in ended.getheader("Set-Cookie")
            query("/api/v1/status", 401, cookie=cookie)
            link = urllib.parse.urlsplit(fixture["link"])
            assert link.hostname == "127.0.0.1"
            for status in (200, 403):
                conn = http.client.HTTPConnection("127.0.0.1", link.port, timeout=10)
                conn.request("GET", link.path + "?" + link.query)
                reply = conn.getresponse()
                reply.read()
                conn.close()
                assert reply.status == status, ("private link", reply.status, status)
            out, err = child.communicate(b"passed\n", timeout=14)
            assert child.returncode == 0 and b"1 passed" in out
            print(
                "PASS verified loopback TLS, rejected invalid origins and wrong key, private cookie attributes, status, offline plugin view, logout, session revocation and one-use private URL"
            )
        finally:
            if worker is not None:
                proxy.shutdown()
                worker.join(timeout=3)
            if child.poll() is None:
                child.terminate()
                child.wait(timeout=8)
