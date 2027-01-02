"""Run private test gxservers in one mesh, over real links on this computer's Tailscale address.

Build the lib test with `cargo test --lib --no-run` in server/ and pass the executable it prints.
Each participant is its own process with a temporary profile and its own app key; this script plays
the app: it reads the mesh, has the participant's key sign the records for a click and applies them. A participant that
is asleep is a stopped process. Nothing touches the real gxserver.
"""
import argparse
from contextlib import ExitStack
import json
import os
import signal
import subprocess
import time

ADDRESS = subprocess.check_output(["tailscale", "ip", "-4"], text=True).split()[0]

ISOLATED_ENV_VARS = (
    "XDG_DATA_HOME", "XDG_CONFIG_HOME", "XDG_STATE_HOME", "XDG_CACHE_HOME", "XDG_RUNTIME_DIR",
    "APPDATA", "LOCALAPPDATA",
    "GHOSTEX_HOME", "ghostex_SETTINGS_PATH", "GHOSTEX_GPUI_CEF_CACHE_DIR",
    "GHOSTEX_COMPONENT_STORE_DIR", "GHOSTEX_ON_DEMAND_CACHE_DIR",
    "GHOSTEX_AGENT_HOOK_STATE_DIR", "GHOSTEX_LIVE_PAGES_DIR", "GHOSTEX_TAILCAT_BIN",
    "GHOSTEX_GXSERVER_AUTH_TOKEN_FILE", "GHOSTEX_GXSERVER_BASE_URL", "GHOSTEX_GXSERVER_DEV_PORT",
    "GHOSTEX_SESSION_TOKEN", "GHOSTEX_SESSION_TOKEN_FILE", "GHOSTEX_GLOBAL_SESSION_REF", "GHOSTEX_SESSION_ID",
    "GHOSTEX_NATIVE_SESSION_ID", "GHOSTEX_SESSION_STATE_FILE",
    "GHOSTEX_PROMPT_HANDSHAKE_DIR", "GHOSTEX_QUICK_COMPACT_DIR",
    "CODEX_HOME", "CLAUDE_CONFIG_DIR", "CLAUDE_SECURESTORAGE_CONFIG_DIR", "CLAUDE_JOB_DIR",
    "XSWAP_HOME", "T3CODE_HOME", "HERMES_HOME", "GROK_HOME", "COPILOT_HOME", "CURSOR_CONFIG_DIR",
    "OPENCODE_CONFIG_DIR", "KIRO_HOME", "CODEBUDDY_CONFIG_DIR", "QODER_CONFIG_DIR",
    "PI_CONFIG_DIR", "PI_CODING_AGENT_DIR", "VIBE_HOME", "AUTOHAND_HOME", "SARVAM_HOME",
    "FREEBUFF_CONFIG_DIR", "DSH_HOME", "AMP_DATA_DIR", "AMP_CONFIG_DIR", "GOOSE_CONFIG_DIR",
    "MUX_ROOT", "HEX_APPLICATION_SUPPORT_DIR", "GOOGLE_WORKSPACE_CLI_CONFIG_DIR",
    "ZMX_DIR", "ZMX_ROOT", "ZDOTDIR", "MISE_DATA_DIR", "ASDF_DATA_DIR", "ASDF_DIR",
    "UV_TOOL_DIR", "VOXL_TLS_DIR",
)


def _clean_env(server):
    env = {k: v for k, v in os.environ.items() if k not in ISOLATED_ENV_VARS}
    env["GX_MESH_TEST_ID"] = server
    env["GX_MESH_TEST_ADDRESS"] = ADDRESS
    return env


class Participant:
    def __init__(self, server, executable):
        self.server = server
        self.child = subprocess.Popen(
            [executable, "private_mesh_participant", "--ignored", "--nocapture",
             "--test-threads=1"],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
            text=True, env=_clean_env(server))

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
        """What the app would show: the records say who is in, gxserver adds how each is doing."""
        mesh = self.status()["mesh"]
        if not mesh:
            return {}
        listed = self.ask("read", records=mesh["records"])["members"]
        return {m["serverId"]: dict(m, me=m["id"] == mesh["me"],
                                    **mesh["members"].get(m["id"], dict(upToDate=True)))
                for m in listed}

    def click(self, op, **params):
        signed = self.ask("sign", status=self.status(), click=dict(params, op=op))
        if "refused" in signed:
            raise Refused(signed["refused"])
        return signed

    def change(self, op, **params):
        self.mesh("apply", bundle=self.click(op, **params)["bundle"])

    def start(self, on):
        ready = self.mesh("prepare")
        signed = self.click("start", ready=ready, on=on)
        self.mesh("join", bundle=signed["full"], nonce=ready["nonce"])

    def add(self, new, on):
        """One approval: the app here also holds the owner session of the new computer."""
        ready = new.mesh("prepare")
        signed = self.click("add", ready=ready, on=on)
        self.mesh("apply", bundle=signed["bundle"])
        new.mesh("join", bundle=signed["full"], nonce=ready["nonce"])

    def call(self, target):
        return self.ask("call", target=target.server)

    def relay(self, target, path, agent=False, **params):
        return self.ask("relay", target=target.server, path=path, params=params, agent=agent)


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
    until("All three agree on who is in",
          lambda: all(m["upToDate"] for p in (a, b, c) for m in p.members().values()))
    assert all(refused(x, y) for x, y in [(a, b), (b, c), (c, a)])
    passed("Agent access starts off everywhere")
    assert b.ask("olderLink", target="SMc")["open"]
    passed("A switch nobody touched leaves an older link alone")

    for who in ("SMa", "SMb", "SMc"):
        a.change("access", server=who, on=True)
    until("Switched on from A, B reaches C directly", lambda: reaches(b, c, "Direct"))
    until("and C reaches B", lambda: reaches(c, b, "Direct"))
    b.ask("blockDirect", on=True)
    assert reaches(b, c, "Backup")
    passed("With the direct way blocked, the hub passes it on")
    b.ask("blockDirect", on=False)

    project = b.relay(c, "/api/listProjects")["body"]["result"]["projects"][0]["projectId"]
    for way in ("Direct", "Backup"):
        b.ask("blockDirect", on=way == "Backup")
        # The token file counts as an agent for "Only when I'm away", so the start says it is light.
        start = dict(projectId=project, kind="agent", agentId="claude", title=way,
                     startCheck=dict(light=True))
        at_a_level = dict(start, launchSettings=dict(acceptAllMode="enabled"))
        mine = b.relay(c, "/api/createSession", **at_a_level)
        assert (mine["status"], mine["route"]) == (200, way), mine
        assert b.relay(c, "/api/createSession", agent=True, **at_a_level)["status"] == 403
        # B passes this one on, and C keeps the mark only from the user.
        marked = dict(start, runtimeSettings=dict(gbot=dict(botId="B1")))
        for agent in (False, True):
            made = b.relay(c, "/api/createSession", agent=agent, **marked)
            assert (made["status"], made["route"]) == (200, way), made
            assert ("gbot" in made["body"]["result"]["session"]["runtimeSettings"]) != agent, made
        passed(f"{way}: a level counts from the user, a start without one from anybody")
    b.ask("blockDirect", on=False)

    c.change("access", server="SMc", on=False)
    until("C turned its own access off: B and A are refused",
          lambda: refused(b, c) and refused(a, c) and refused(c, a))
    # C refuses at its own door at once; B's own copy hears a moment later.
    until("The off switch covers an older link too",
          lambda: not b.ask("olderLink", target="SMc")["open"])
    assert reaches(a, b)
    passed("A and B carry on")
    expect_refused("Nobody else can turn that on again",
                   lambda: a.change("access", server="SMc", on=True))
    c.change("access", server="SMc", on=True)
    until("On again", lambda: reaches(b, c) and reaches(c, a))

    old = dict(id="remote-old", name="Old VM", sshHost="192.0.2.7", disabled=True)
    b.ask("save", rows=[old])
    until("A switched-off saved computer that is none of them blocks none of them",
          lambda: reaches(b, c) and reaches(c, b) and reaches(b, a) and reaches(a, b), 5)
    b.ask("save", rows=[dict(old, computerServerId="SMc")])
    until("One that is C blocks C, both ways", lambda: refused(b, c) and refused(c, b))
    assert reaches(b, a) and reaches(a, b)
    about = b.members()
    assert about["SMc"]["blockedBy"] == "Old VM" and about["SMa"]["blockedBy"] is None
    passed("and only C, and B says which entry does it")
    # All four have this computer's one address, so an entry with nothing but that is each of them.
    records = [json.loads(r["body"]) for r in b.status()["mesh"]["records"]["records"]]
    first = next(r for r in records if "member" in r)
    address = first["member"]["end"]["address"].rsplit(":", 1)[0]
    b.ask("save", rows=[dict(old, sshHost=address)])
    until("One that matches only by address blocks who is there",
          lambda: refused(b, c) and refused(c, b) and refused(b, a))
    b.ask("save", rows=[dict(old, id=7)])
    until("One with a broken id blocks everyone", lambda: refused(b, c) and refused(a, b))
    b.ask("save", rows=[])
    until("Entry removed: C is back", lambda: reaches(b, c) and reaches(c, b))

    a.sleep()
    assert reaches(b, c, "Direct") and reaches(c, b, "Direct")
    passed("Hub asleep: B and C carry on directly")
    b.change("hub", server="SMb")
    until("B made itself the hub, and C heard while A slept",
          lambda: c.members()["SMb"]["hub"])
    a.wake()
    until("A heard when it woke", lambda: a.members()["SMb"]["hub"], 75)

    def signed():
        ready = d.mesh("prepare")
        return ready["nonce"], c.click("add", ready=ready, on=True)

    older, replaced = signed()
    nonce, genuine = signed()
    expect_refused("A newer approval replaces the one before it",
                   lambda: d.mesh("join", bundle=replaced["full"], nonce=older))
    forged = json.loads(json.dumps(genuine["bundle"]))
    record = forged["records"][0]
    record["signature"] = d.ask("sign", status=c.status(), click=dict(
        op="access", server="SMa", on=True))["bundle"]["records"][0]["signature"]
    expect_refused("A record with a stranger's signature is refused",
                   lambda: a.mesh("apply", bundle=forged))
    record["signature"] = genuine["bundle"]["records"][0]["signature"]
    record["body"] = record["body"].replace('"on"', '"off"')
    expect_refused("A record changed after it was signed is refused",
                   lambda: a.mesh("apply", bundle=forged))
    expect_refused("Joining without having been added is refused",
                   lambda: d.mesh("join", bundle=c.status()["mesh"]["records"], nonce=nonce))
    # The refusals above are worth something only if the very same record, untouched, gets in.
    nonce, genuine = signed()
    c.mesh("apply", bundle=genuine["bundle"])
    expect_refused("A wrong nonce is refused and leaves the right one alone",
                   lambda: d.mesh("join", bundle=genuine["full"], nonce=[0] * 32))
    d.mesh("join", bundle=genuine["full"], nonce=nonce)
    until("The same record with C's own signature and nonce: D reaches A and B",
          lambda: reaches(d, a) and reaches(d, b) and reaches(a, d))

    # C lets D in anew just before A removes it, and nobody hears of that until later.
    late = c.click("add", ready=d.mesh("prepare"), on=True)
    c.sleep()
    a.change("remove", server="SMd")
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
    c.mesh("apply", bundle=late["bundle"])
    until("C's addition from before the removal arrives late: D is listed, but off",
          lambda: all(p.members().get("SMd", {}).get("access") == "off" for p in (a, b, c)))
    for p in (a, b, c):
        assert not p.ask("olderLink", target="SMd")["open"] and refused(p, d)
    passed("and it opens nothing, on older links either")
    a.change("remove", server="SMd")
    until("D is out again", lambda: all("SMd" not in p.members() for p in (a, b, c)))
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

    b.change("access", server="SMd", on=False)
    until("D is off in the mesh", lambda: a.members()["SMd"]["access"] == "off")
    b.change("remove", server="SMa")
    until("The computer that started the mesh can be removed",
          lambda: a.status()["mesh"] is None and "SMa" not in c.members())
    assert reaches(b, c)
    passed("The rest still reach each other")
    assert not a.ask("olderLink", target="SMd")["open"]
    assert a.ask("olderLink", target="SMb")["open"]
    passed("Out of the mesh, A still keeps D off on older links")
    c.change("remove", server="SMc")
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
