"""Smoke test a built gxserver and its isolated profile. Never use a real key.

Run with a path to a gxserver binary. No secret in flags, environment, or
fixtures. Scan the complete isolated home (including SQLite, logs, queues,
crashes, telemetry spools, notifications, pages and search data) and stdout.
Additional paths can be supplied for a browser profile or screenshots from
the same test. Pixel checks require OCR, in addition to the byte scan.
"""
import base64
import json
import os
from pathlib import Path
import socket
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.request

MARKER = b"ghp_" + b"Invented707" + b"Marker123456789"
NEEDLES = (MARKER, base64.b64encode(MARKER), MARKER.decode().encode("utf-16-le"))


def clean(data):
    if any(value in data for value in NEEDLES):
        raise AssertionError("Private marker escaped")


def scan(path, saved):
    if path.is_symlink() or path == saved:
        return
    if path.is_dir():
        for child in path.iterdir():
            scan(child, saved)
    elif path.is_file():
        clean(os.fsencode(path))
        with path.open("rb") as file:
            tail = b""
            while chunk := file.read(1024 * 1024):
                clean(tail + chunk)
                tail = chunk[-128:]


def exercise(home, server, port):
    for _ in range(300):
        token = next(home.glob("**/gxserver/auth/token"), None)
        if token and token.stat().st_size:
            break
        assert server.poll() is None, "Server stopped"
        time.sleep(0.1)
    else:
        raise RuntimeError("No isolated daemon token")
    body = json.dumps({"requestId": "private-smoke", "params": {
        "projectId": "Ptest", "sessionId": "Gtest", "requestId": "composer-secret",
        "answer": {"type": "attach", "keep": "week", "secret": MARKER.decode()},
    }}).encode()
    request = urllib.request.Request(f"http://127.0.0.1:{port}/api/answerSecretRequest",
                                     data=body, headers={"Content-Type": "application/json"})
    for _ in range(200):
        try:
            urllib.request.urlopen(request, timeout=5)
        except urllib.error.HTTPError as err:
            assert err.code in (401, 403), err.code
            clean(err.read())
            break
        except urllib.error.URLError:
            time.sleep(0.1)
        else:
            raise AssertionError("Anonymous attachment accepted")
    request.add_header("Authorization", "Bearer " + token.read_text().strip())
    with urllib.request.urlopen(request, timeout=10) as response:
        reply = response.read()
    clean(reply)
    path = Path(json.loads(reply)["result"]["file"])
    assert home in path.parents and path.parent.name == "secret-requests"
    assert path.read_bytes() == MARKER
    if os.name == "posix":
        assert path.stat().st_mode & 0o777 == 0o600
        assert path.parent.stat().st_mode & 0o777 == 0o700
    args = Path(f"/proc/{server.pid}/cmdline")
    if args.exists():
        clean(args.read_bytes())
    return path


def main():
    with tempfile.TemporaryDirectory() as root:
        home = Path(root)
        with socket.socket() as sock:
            sock.bind(("127.0.0.1", 0))
            port = sock.getsockname()[1]
        env = {k: v for k, v in os.environ.items() if k in ("PATH", "SYSTEMROOT", "WINDIR")}
        env.update(HOME=root, GHOSTEX_HOME=root, GHOSTEX_GXSERVER_DEV_PORT=str(port),
                   GHOSTEX_AGENT_SKILLS_REMOTE="off", GHOSTEX_TELEMETRY_DISABLED="1")
        with (home / "output").open("wb") as output:
            server = subprocess.Popen([str(Path(sys.argv[1]).resolve()), "--foreground"],
                                      cwd=root, env=env, stdout=output, stderr=subprocess.STDOUT)
            try:
                saved = exercise(home, server, port)
            finally:
                server.terminate()
                try:
                    server.wait(timeout=10)
                except subprocess.TimeoutExpired:
                    server.kill()
                    server.wait()
        scan(home, saved)
        for extra in sys.argv[2:]:
            scan(Path(extra), saved)
        print("Private attachment passed")


if __name__ == "__main__":
    main()
