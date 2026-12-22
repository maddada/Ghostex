"""Run private test gxservers in one mesh, over real links on this computer's Tailscale address.

Build the lib test with `cargo test --lib --no-run` in server/ and pass the executable it prints.
Each participant is its own process with a temporary profile and its own app key; this script plays
the app: it asks for a draft, has the participant's key sign it and applies it. A participant that
is asleep is a stopped process. Nothing touches the real gxserver.
"""
import argparse
from contextlib import ExitStack
import json
import os
import signal
import subprocess
import time

LIST = "ghostex-mesh-list-v1\n"
REMOVAL = "ghostex-mesh-removal-v1\n"


class Participant:
    def __init__(self, server, executable):
        self.server = server
        self.child = subprocess.Popen(
            [executable, "private_mesh_participant", "--ignored", "--nocapture",
             "--test-threads=1"],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
            text=True, env=dict(os.environ, GX_MESH_TEST_ID=server))

    def ready(self):
        for line in self.child.stdout:
            if "PRIVATE READY" in line:
                return
        raise RuntimeError("Test participant did not start")

    def close(self):
        if self.child.poll() is None:
            self.child.send_signal(signal.SIGCONT)
            self.child.stdin.close()
            try:
                self.child.wait(5)
            except subprocess.TimeoutExpired:
                self.child.terminate()
                self.child.wait(10)

    def sleep(self):
        self.child.send_signal(signal.SIGSTOP)

    def wake(self):
        self.child.send_signal(signal.SIGCONT)

    def ask(self, do, **fields):
        print(json.dumps(dict(do=do, **fields)), file=self.child.stdin, flush=True)
        route = "-"
        for line in self.child.stdout:
            if "TRANSPORT " in line:
                route = line.strip().split()[-1]
            if "PRIVATE " in line:
                return dict(json.loads(line.split("PRIVATE ", 1)[1]), route=route)
        raise RuntimeError(f"{self.server} exited unexpectedly")

    def mesh(self, action, **params):
        reply = self.ask("mesh", params=dict(params, action=action))
        if reply["status"] != 200:
            raise Refused(reply["message"])
        return reply["result"]

    def status(self):
        return self.mesh("status")

    def members(self):
        mesh = self.status()["mesh"]
        return {m["serverId"]: m for m in mesh["members"]} if mesh else {}

    def signed(self, domain, body):
        reply = self.ask("sign", payload=domain + body)
        return dict(body=body, signer=reply["signer"], signature=reply["signature"])

    def sign_draft(self, **params):
        signer = self.ask("sign", payload="")["signer"]
        draft = self.mesh("draft", signer=signer, **params)
        bundle = dict(log=[], removals=[])
        if draft.get("list"):
            bundle["log"].append(self.signed(LIST, draft["list"]))
        if draft.get("removal"):
            bundle["removals"].append(self.signed(REMOVAL, draft["removal"]))
        return bundle

    def change(self, **params):
        self.mesh("apply", bundle=self.sign_draft(**params))

    def start(self, on):
        nonce = self.mesh("prepare")["nonce"]
        self.mesh("join", bundle=self.sign_draft(op="start", on=on), nonce=nonce)

    def add(self, new, on):
        """One approval: the app here also holds the owner session of the new computer."""
        ready = new.mesh("prepare")
        bundle = self.sign_draft(op="add", end=ready["end"], ownerKey=ready["ownerKey"], on=on)
        self.mesh("apply", bundle=bundle)
        new.mesh("join", bundle=bundle, nonce=ready["nonce"])

    def call(self, target):
        return self.ask("call", target=target.server)


class Refused(Exception):
    pass


def passed(what, detail=""):
    print(f"PASS   {what:58} {detail}", flush=True)


def until(what, check, seconds=20):
    began = time.monotonic()
    while time.monotonic() - began < seconds:
        if check():
            return passed(what, f"{time.monotonic() - began:.1f}s")
        time.sleep(0.2)
    raise RuntimeError(f"FAIL   {what}")


def reaches(source, target, route=None):
    reply = source.call(target)
    return reply["status"] == 200 and reply["ok"] and route in (None, reply["route"])


def refused(source, target, statuses=(403, 404)):
    return source.call(target)["status"] in statuses


def expect_refused(what, act):
    try:
        act()
    except Refused as error:
        return passed(what, str(error)[:60])
    raise RuntimeError(f"FAIL   {what}: it was accepted")


def exercise(a, b, c, d):
    print("Private gxservers   /   one mesh   /   " + time.strftime("%Y-%m-%d %H:%M %Z"))
    assert a.call(b)["status"] == 404
    passed("Before the mesh, no computer reaches another")

    a.start(on=False)
    a.add(b, on=False)
    a.add(c, on=False)
    until("B heard of C, though nobody approved anything on B",
          lambda: set(b.members()) == {"SMa", "SMb", "SMc"})
    until("All three hold the same list",
          lambda: all(m["upToDate"] for p in (a, b, c) for m in p.members().values()))
    assert all(refused(x, y) for x, y in [(a, b), (b, c), (c, a)])
    passed("Agent access starts off everywhere")
    assert b.ask("olderLink", target="SMc")["open"]
    passed("A switch nobody touched leaves an older link alone")

    for who in ("SMa", "SMb", "SMc"):
        a.change(op="access", server=who, on=True)
    until("Switched on from A, B reaches C directly", lambda: reaches(b, c, "Direct"))
    until("and C reaches B", lambda: reaches(c, b, "Direct"))
    b.ask("blockDirect", on=True)
    assert reaches(b, c, "Backup")
    passed("With the direct way blocked, the hub passes it on")
    b.ask("blockDirect", on=False)

    c.change(op="access", server="SMc", on=False)
    until("C turned its own access off: B and A are refused",
          lambda: refused(b, c) and refused(a, c) and refused(c, a))
    # C refuses at its own door at once; B's own copy hears a moment later.
    until("The off switch covers an older link too",
          lambda: not b.ask("olderLink", target="SMc")["open"])
    assert reaches(a, b)
    passed("A and B carry on")
    c.change(op="access", server="SMc", on=True)
    until("On again", lambda: reaches(b, c) and reaches(c, a))

    a.sleep()
    assert reaches(b, c, "Direct") and reaches(c, b, "Direct")
    passed("Hub asleep: B and C carry on directly")
    b.change(op="hub", server="SMb")
    until("B made itself the hub, and C heard while A slept",
          lambda: c.members()["SMb"]["hub"])
    a.wake()
    until("A heard when it woke", lambda: a.members()["SMb"]["hub"], 75)

    def drafted():
        ready = d.mesh("prepare")
        return ready, c.sign_draft(op="add", end=ready["end"], ownerKey=ready["ownerKey"], on=True)

    ready, genuine = drafted()
    expect_refused("Joining with another approval's nonce is refused",
                   lambda: d.mesh("join", bundle=genuine, nonce=[0] * 32))
    expect_refused("and that used the approval up: the right one is late",
                   lambda: d.mesh("join", bundle=genuine, nonce=ready["nonce"]))
    ready, genuine = drafted()
    forged = json.loads(json.dumps(genuine))
    forged["log"][0]["signature"] = d.signed(LIST, forged["log"][0]["body"])["signature"]
    expect_refused("A list with a bad signature is refused", lambda: a.mesh("apply", bundle=forged))
    forged["log"][0] = d.signed(LIST, forged["log"][0]["body"])
    expect_refused("A stranger's list is refused", lambda: a.mesh("apply", bundle=forged))
    # The refusals above are worth something only if the very same list, really signed, gets in.
    c.mesh("apply", bundle=genuine)
    d.mesh("join", bundle=genuine, nonce=ready["nonce"])
    until("The same list with C's own signature and nonce: D reaches A and B",
          lambda: reaches(d, a) and reaches(d, b) and reaches(a, d))

    c.sleep()
    a.change(op="remove", server="SMd")
    until("A removed D while C slept: A and B refuse it",
          lambda: refused(d, a, (403, 404, 502)) and refused(d, b, (403, 404, 502)))
    until("D was told and dropped its membership", lambda: d.status()["mesh"] is None)
    assert d.status()["wasRemoved"]
    c.wake()
    until("C heard of the removal when it woke", lambda: "SMd" not in c.members(), 75)
    assert refused(c, d) and refused(d, c)
    for p in (a, b, c):
        assert not p.ask("olderLink", target="SMd")["open"]
    passed("No computer lets D back in over an older link")
    a.mesh("allowAgain", server="SMd")
    assert a.ask("olderLink", target="SMd")["open"] and not b.ask("olderLink", target="SMd")["open"]
    passed("Allowed again on A, and only there")
    b.add(d, on=True)
    until("Added again with a new identity, D works everywhere",
          lambda: all(reaches(d, p) and reaches(p, d) for p in (a, b, c)))

    c.ask("removeSaved", target="SMa")
    until("Removed from C's saved computers: A and C are shut",
          lambda: refused(c, a) and refused(a, c, (403,)))
    assert reaches(b, a) and reaches(b, c)
    passed("The others carry on")

    b.change(op="remove", server="SMa")
    until("The computer that started the mesh can be removed",
          lambda: a.status()["mesh"] is None and "SMa" not in c.members())
    assert reaches(b, c) and reaches(c, d)
    passed("The rest still reach each other")
    c.change(op="remove", server="SMc")
    until("A computer can leave by itself",
          lambda: c.status()["mesh"] is None and set(b.members()) == {"SMb", "SMd"})
    print("ALL PASSED")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("executable")
    executable = parser.parse_args().executable
    with ExitStack() as stack:
        everyone = []
        for name in ("SMa", "SMb", "SMc", "SMd"):
            everyone.append(Participant(name, executable))
            stack.callback(everyone[-1].close)
        for participant in everyone:
            participant.ready()
        exercise(*everyone)
