"""Run three private test gxservers on two Tailscale computers.

On each computer build the lib test with cargo test --manifest-path
server/Cargo.toml -p gxserver-core --lib --no-run. Pass the two resulting executables and
an SSH destination. Only the test executables are started. The local host
runs the first endpoint and a separate main computer in different homes.

With --main-coordinator it checks instead which main coordinator two linked
computers name for a project they share. "-" as the SSH destination starts the
second endpoint on this computer, where each GX_PAIR_TEST_ID (Sa, Sb and Sh)
then needs a Tailscale address of its own.
"""
import argparse
from contextlib import ExitStack
import json
import os
import shlex
import subprocess
import time

RETRY_SECONDS = 15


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
    env["GX_PAIR_TEST_ID"] = server
    return env


class Participant:
    def __init__(self, server, executable, remote=None):
        args = [executable, "private_pair_participant", "--ignored", "--nocapture",
                "--test-threads=1"]
        if remote:
            unset_prefix = "env " + " ".join(f"-u {k}" for k in ISOLATED_ENV_VARS) + " "
            args = [*shlex.split(os.environ.get("SSH", "ssh")), "-o", "BatchMode=yes",
                    "--", remote, unset_prefix + "GX_PAIR_TEST_ID=" + server + " " + shlex.join(args)]
        self.child = subprocess.Popen(
            args, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True,
            env=_clean_env(server))
        self.server = server

    def ready(self):
        for line in self.child.stdout:
            if "PRIVATE READY" in line:
                return
        raise RuntimeError("Test participant did not start")

    def close(self):
        if self.child.poll() is None:
            self.child.stdin.close()
            try:
                self.child.wait(10)
            except subprocess.TimeoutExpired:
                self.child.terminate()
                self.child.wait(10)

    def call(self, action, **fields):
        print(json.dumps(dict(action=action, **fields)), file=self.child.stdin, flush=True)
        route = "-"
        for line in self.child.stdout:
            if "TRANSPORT " in line:
                route = line.strip().split()[-1]
            if "PRIVATE " in line:
                result = json.loads(line.split("PRIVATE ", 1)[1])
                if action != "probe" and result.get("error"):
                    raise RuntimeError(result["error"])
                result["route"] = route
                return result
        raise RuntimeError("Test participant exited unexpectedly")


def approve_pair(a, b, hub, omit_switch=False):
    hub.call("save_endpoints", servers=[a.server, b.server])
    left, right, main = [p.call("prepare") for p in (a, b, hub)]
    pair_id = main["nonce"]
    entry = dict(pair=dict(id=pair_id, ends=[left["end"], right["end"]],
                           hub=main["end"]["address"]),
                 hub_id=hub.server, hub_name="Test relay", enabled=False)
    if omit_switch:
        del entry["enabled"]
    for participant in (hub, a, b):
        reply = participant.call("allow", id=pair_id, entry=entry)
        if reply.get("enabled") is not False:
            raise RuntimeError("Approval did not confirm Agent access off")
    return pair_id


def enable_pair(a, b, pair_id):
    for participant in (a, b):
        participant.call("access", id=pair_id, enabled=True)


def exercise(a, b, hub):
    def check(phase, route=None, blocked=False, statuses=(403,)):
        for source, target, direction in [(a, b, "A -> B"), (b, a, "B -> A")]:
            began = time.monotonic()
            result = source.call("probe", target=target.server, blocked=blocked)
            # After a failure, background questions rest for a few seconds (reachability.rs).
            while route and result["status"] == 502 and time.monotonic() - began < RETRY_SECONDS:
                time.sleep(0.5)
                result = source.call("probe", target=target.server, blocked=blocked)
            waited = time.monotonic() - began
            if route:
                passed = result["status"] == 200 and result["ok"] is True and result["route"] == route
            else:
                passed = result["status"] in statuses
            print(f'{"PASS" if passed else "FAIL"}   {phase:31} {direction}    '
                  f'{result["status"]}   {result["route"]:6}   {waited:.1f}s', flush=True)
            if not passed:
                raise RuntimeError(result.get("message") or "Wrong route or status")

    def approve(omit_switch=False):
        return approve_pair(a, b, hub, omit_switch)

    def enable(pair_id):
        enable_pair(a, b, pair_id)

    print("Private gxservers   /   listSessions   /   " + time.strftime("%Y-%m-%d %H:%M %Z"))
    print("PASS   Regular client refused on all three private servers")
    check("Never approved", statuses=(404,))
    pair_id = approve(omit_switch=True)
    check("Missing switch defaults off")
    a.call("access", id=pair_id, enabled=True)
    check("Only A enabled")
    check("Only A enabled, via backup", blocked=True)
    b.call("access", id=pair_id, enabled=True)
    check("Direct", "Direct")
    check("Direct blocked", "Backup", True)
    b.call("access", id=pair_id, enabled=False)
    check("Switch off on B")
    check("Off with direct blocked", blocked=True)
    if not b.call("mixed", target=a.server)["denied"]:
        raise RuntimeError("The legacy registration bypassed the off switch")
    print("PASS   Existing link blocked by off switch")
    b.call("access", id=pair_id, enabled=True)
    b.call("remove", id=pair_id)
    check("Removed on B", statuses=(404, 502))
    check("Removed with direct blocked", blocked=True, statuses=(404, 502))
    for participant in (a, hub):
        participant.call("remove", id=pair_id)
    pair_id = approve()
    enable(pair_id)
    check("Fresh approval", "Direct")
    # Leave both owner tunnels unavailable at removal, then restore just A's.
    # The signed direct acknowledgement covers B even after its tunnel is deleted.
    for delete_saved in (False, True):
        if delete_saved:
            hub.call("save_endpoints", servers=[a.server])
        else:
            hub.call("remove", id=pair_id)
        pending = hub.call("list")["pendingRemovals"]
        assert pending == [{"id": pair_id, "servers": [a.server, b.server]}]
        check("Pending removal, backup stopped", blocked=True, statuses=(502,))
        reply = a.call("remove", id=pair_id, removingHub=hub.server)
        assert reply["peerNotified"] is True
        hub.call("confirmRemoval", id=pair_id, server=a.server)
        listed = hub.call("list")
        assert not listed["pendingRemovals"]
        assert listed["cleanupRemovals"] == [{"id": pair_id, "servers": [b.server]}]
        hub.call("confirmRemoval", id=pair_id, server=b.server)
        assert not hub.call("list")["pendingRemovals"]
        check("Delayed removal reached both", statuses=(404, 502))
        pair_id = approve()
        check("Reapproved with access off")
        enable(pair_id)
    b.call("removeBackup", id=pair_id)
    check("Backup removed", blocked=True, statuses=(502,))
    check("Direct still allowed", "Direct")
    for participant in (a, b, hub):
        participant.call("remove", id=pair_id)
    pair_id = approve()
    enable(pair_id)
    check("Backup reapproved", "Backup", True)
    hub.close()
    check("Hub off, direct blocked", blocked=True, statuses=(502,))
    check("Hub off, direct restored", "Direct")
    a.call("remove", id=pair_id)
    check("Removed on A", statuses=(404, 502))
    print("PASS   All private route checks completed.")


def main_coordinator(a, b, hub):
    """A project on two computers has one main coordinator, the one the user picked last."""
    def check(phase, participant, leads, write_to):
        project = participant.call("joined_main")["projects"][0]
        found = project["main"]["title"], project["writeTo"]["title"]
        passed = found == (leads, write_to)
        print(f'{"PASS" if passed else "FAIL"}   {phase:16} {participant.server} names '
              f'{found[0]}, writes to {found[1]}', flush=True)
        if not passed:
            raise RuntimeError(f"Expected {leads}, writing to {write_to}")

    a.call("add_main", title="Garden PM", picked=False)
    b.call("add_main", title="Greenhouse lead", picked=True)
    check("Not linked", a, "Garden PM", "Garden PM")
    check("Not linked", b, "Greenhouse lead", "Greenhouse lead")
    enable_pair(a, b, approve_pair(a, b, hub))
    # A round of answers counts for a few seconds.
    time.sleep(4)
    check("Linked", a, "Greenhouse lead", "Greenhouse lead")
    check("Linked", b, "Greenhouse lead", "Greenhouse lead")
    b.close()
    time.sleep(4)
    check("B switched off", a, "Greenhouse lead", "Garden PM")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("local_executable")
    parser.add_argument("ssh_destination")
    parser.add_argument("remote_executable")
    parser.add_argument("--main-coordinator", action="store_true")
    options = parser.parse_args()
    with ExitStack() as stack:
        def launch(*args):
            participant = Participant(*args)
            stack.callback(participant.close)
            participant.ready()
            return participant

        remote = None if options.ssh_destination == "-" else options.ssh_destination
        run = main_coordinator if options.main_coordinator else exercise
        run(launch("Sa", options.local_executable),
            launch("Sb", options.remote_executable, remote),
            launch("Sh", options.local_executable))
