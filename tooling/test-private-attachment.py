"""Smoke test a built gxserver and its isolated profile. Never use a real key.

Run with a path to a gxserver binary. No secret in flags, environment, or
fixtures. Scan the complete isolated home (including SQLite, logs, queues,
crashes, telemetry spools, notifications, pages and search data) and stdout.
Additional paths can be supplied for a browser profile or screenshots from
the same test. PNG captures require tesseract for an additional best-effort visual check.

For an end-to-end check, paste the synthetic marker in an isolated chat,
save and send it, then supply --chat-home plus the test agent's transcript
or captured terminal history with --delivery (repeat once per mode).

"""
import argparse
import base64
import json
import os
from pathlib import Path
import socket
import subprocess
import tempfile
import time
import urllib.error
import urllib.request

MARKER = b"ghp_" + b"Invented707" + b"Marker123456789"
# Include each possible alignment inside a base64-encoded JSON envelope.
NEEDLES = (MARKER, MARKER.decode().encode("utf-16-le"), *(
    base64.b64encode(MARKER[offset:])[:32] for offset in range(3)
))


def clean(data):
    if any(value in data for value in NEEDLES):
        raise AssertionError("Private marker escaped")


def scan(path, saved):
    if path.is_symlink() or path in saved:
        return
    if path.is_dir():
        for child in path.iterdir():
            scan(child, saved)
    elif path.is_file():
        clean(os.fsencode(path))
        if path.suffix.lower() == ".png":
            words = subprocess.check_output(["tesseract", str(path), "stdout", "--psm", "11"],
                                            stderr=subprocess.DEVNULL)
            clean(words)
            if b"invented707" + b"marker" in b"".join(words.lower().split()):
                raise AssertionError("Private marker visible in screenshot")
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
    request = urllib.request.Request(f"http://127.0.0.1:{port}/api/answerSecretRequest?protocolVersion=1",
                                     data=body, headers={"Content-Type": "application/json"})
    for _ in range(200):
        try:
            urllib.request.urlopen(request, timeout=5)
        except urllib.error.HTTPError as err:
            if err.code == 503:
                time.sleep(0.1)
                continue
            assert err.code in (401, 403), err.code
            clean(err.read())
            break
        except urllib.error.URLError:
            time.sleep(0.1)
        else:
            raise AssertionError("Anonymous attachment accepted")
    else:
        raise RuntimeError("Did not receive the expected access refusal")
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


def check_chat_home(home, deliveries):
    # An isolated UI run sends the same made-up attachment in each chat mode.
    # Exclude only files with the exact marker bytes, never their parent.
    folder = home / "state" / "secret-requests"
    files = [p for p in folder.iterdir() if len(p.name) == 32 and not p.is_symlink()]
    assert files and all(p.read_bytes() == MARKER for p in files)
    if os.name == "posix":
        assert all(p.stat().st_mode & 0o777 == 0o600 for p in files)
        assert folder.stat().st_mode & 0o777 == 0o700
    scan(home, set(files))
    for delivery in deliveries:
        data = delivery.read_bytes()
        clean(data)
        assert any(p.name.encode() in data for p in files), "No private file reference delivered"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("server", type=Path)
    parser.add_argument("extra", type=Path, nargs="*")
    parser.add_argument("--chat-home", type=Path, help="Isolated chat profile after sending the marker")
    parser.add_argument("--delivery", type=Path, action="append", default=[])
    args = parser.parse_args()
    if args.delivery and not args.chat_home:
        parser.error("--delivery requires --chat-home")
    if args.chat_home:
        check_chat_home(args.chat_home, args.delivery)
    with tempfile.TemporaryDirectory() as root:
        home = Path(root)
        with socket.socket() as sock:
            sock.bind(("127.0.0.1", 0))
            port = sock.getsockname()[1]
        env = {k: v for k, v in os.environ.items() if k in ("PATH", "SYSTEMROOT", "WINDIR")}
        env.update(HOME=root, GHOSTEX_HOME=root, GHOSTEX_GXSERVER_DEV_PORT=str(port),
                   ZMX_DIR=str(home / "zmx"), GHOSTEX_OWNER_KEYS_STORE="file",
                   GHOSTEX_AGENT_SKILLS_REMOTE="off", GHOSTEX_TELEMETRY_DISABLED="1")
        with (home / "output").open("wb") as output:
            server = subprocess.Popen([str(args.server.resolve()), "--foreground"],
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
        scan(home, {saved})
        for extra in args.extra:
            assert extra.exists(), "Missing output to scan"
            scan(extra, set())
        print("Private attachment passed")


if __name__ == "__main__":
    main()
