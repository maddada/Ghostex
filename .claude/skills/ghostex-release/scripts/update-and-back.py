#!/usr/bin/env python3
"""Do terminals started in the published Ghostex survive the update to a new build, and going back?

  update-and-back.py <folder> start <published app> --test-server <name>
  update-and-back.py <folder> swap <app>     put that app in the first one's place, as an update does, and check
  update-and-back.py <folder> check          check again, for example after typing in the window
  update-and-back.py <folder> cleanup        end the terminals and the server, delete the app copy

<app> is a Ghostex.app (macOS) or an unpacked opt/ghostex folder (Linux). <folder> is a new folder on the
internal disk. The test server gives the home, the port and the variables: start it once with `cargo xtask
test-server start --name <name>` and stop it. This script then runs each app's own gxserver on that home,
because a test server always takes zmx from the checkout and would never run the one inside the app.
Exits 1 when a check fails.
"""

import hashlib
import json
import os
import re
import shlex
import shutil
import signal
import subprocess
import sys
import time

MAC = sys.platform == "darwin"
LSREGISTER = "/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister"
LINES = 3000
COUNTER = "i=0; while :; do i=$((i+1)); echo tick-$i-end; sleep 0.2; done"

if len(sys.argv) < 3 or sys.argv[2] not in ("start", "swap", "check", "cleanup"):
    sys.exit(__doc__)
folder, action, rest = os.path.abspath(sys.argv[1]), sys.argv[2], sys.argv[3:]
app = os.path.join(folder, "Ghostex.app" if MAC else "ghostex")
package = os.path.join(app, "Contents/Resources/Web/gxserver" if MAC else "gxserver")
state_file = os.path.join(folder, "state.json")
failed = []


def check(what, ok, note=""):
    print(f"{'PASS' if ok else 'FAIL'}  {what}" + ("" if ok else f"  ({str(note)[:300]})"))
    if not ok:
        failed.append(what)


def in_home(command, **options):
    """Runs a command with the test server's variables and the app's own programs, none of the caller's."""
    env_file = os.path.expanduser(f"~/.local/share/agent-work/Ghostex/test-servers/{state['server']}/env.sh")
    bin_folder = shlex.quote(package + "/bin")
    setup = (
        f"source {shlex.quote(env_file)} || exit\nexport PATH={bin_folder}:$PATH "
        f"GHOSTEX_GXSERVER_BIN={bin_folder}/gxserver GHOSTEX_GXSERVER_CLI={bin_folder}/gxserver\ncd {shlex.quote(folder)} || exit\n"
    )
    return subprocess.run(["bash", "-c", setup + command], capture_output=True, text=True, timeout=90, **options)


def ghostex(command):
    return in_home("ghostex " + command).stdout


def save():
    with open(state_file, "w") as file:
        json.dump(state, file, indent=1)


def processes(root=None):
    """pid -> [start time, program], of the zmx that holds the program `root` and all under it, or of everything."""
    children, found, parent = {}, {}, {}
    env = dict(os.environ, LC_ALL="C")
    listing = subprocess.run(["ps", "-axo", "pid=,ppid=,lstart=,comm="], capture_output=True, text=True, env=env).stdout
    for line in listing.splitlines():
        part = line.split(None, 7)
        if len(part) == 8:
            children.setdefault(part[1], []).append(part[0])
            found[part[0]], parent[part[0]] = [" ".join(part[2:7]), part[7]], part[1]
    if root is None:
        return found
    result, todo = {}, [parent.get(str(root))]
    while todo:
        pid = todo.pop()
        if pid in found:
            result[pid] = found[pid]
            todo += children.get(pid, [])
    return result


def terminals():
    """zmx name -> pid of the program in the terminal. The zmx that holds it is its parent."""
    result = {}
    for line in in_home("zmx list").stdout.splitlines():
        name, pid = re.search(r"\bname=(\S+)", line), re.search(r"\bpid=(\d+)", line)
        if name and pid:
            result[name.group(1)] = pid.group(1)
    return result


def stop_server():
    """Only the server ends; its terminals are programs of their own, as in a real update."""
    pid = state.pop("pid", None)
    if pid and processes().get(str(pid), ["", ""])[0] == state.get("pid_started"):
        os.kill(pid, signal.SIGTERM)
        for _ in range(150):
            if str(pid) not in processes():
                return
            time.sleep(0.1)
        sys.exit(f"the server (pid {pid}) did not stop")


def put_in_place(source):
    source = os.path.abspath(source.rstrip("/"))
    if not os.path.exists(os.path.join(source, os.path.relpath(package, app), "bin/gxserver")):
        sys.exit(f"{source} has no gxserver where this script expects one")
    old = app + ".old"
    if os.path.exists(app):
        os.rename(app, old)
    subprocess.run(["ditto", source, app] if MAC else ["cp", "-a", source, app], check=True)
    if os.path.exists(old):
        if MAC:
            subprocess.run([LSREGISTER, "-u", old], capture_output=True)
        # The update deletes the old app too, while terminals started from it still run.
        shutil.rmtree(old)


def start_server():
    log = os.path.join(folder, "server.log")
    out = in_home(f"nohup {shlex.quote(package)}/bin/gxserver --foreground >> {shlex.quote(log)} 2>&1 < /dev/null & echo $!")
    state["pid"] = int(out.stdout.split()[-1])
    for _ in range(100):
        time.sleep(0.3)
        if in_home("ghostex projects --json").returncode == 0:
            break
    else:
        sys.exit(f"the server did not start, see {log}")
    state["pid_started"] = processes()[str(state["pid"])][0]
    save()


def new_terminal(title, command):
    before = set(terminals())
    answer = ghostex(f"create-session {title} --project-id {state['project']} --start --json")
    ref = re.search(r"S\w+:P\w+:G\w+", answer).group(0)
    for _ in range(50):
        time.sleep(0.2)
        if set(terminals()) - before:
            break
    time.sleep(2)
    state["terminals"][title] = {"ref": ref, "zmx": (set(terminals()) - before).pop(), "typed": []}
    send(title, command)


def send(title, text):
    ref = state["terminals"][title]["ref"]
    ghostex(f"send-text {ref} {shlex.quote(text)}")
    ghostex(f"send-key {ref} enter")


def read(title):
    return ghostex(f"read-text {state['terminals'][title]['ref']} --lines {LINES * 3}")


def remember_processes():
    running = terminals()
    for terminal in state["terminals"].values():
        terminal["processes"] = {p: v for p, v in processes(running[terminal["zmx"]]).items() if v[1].split("/")[-1] != "sleep"}


def check_all():
    running = terminals()
    for title, terminal in state["terminals"].items():
        root = running.get(terminal["zmx"])
        now = processes(root) if root else {}
        lost = {p: v for p, v in terminal["processes"].items() if now.get(p) != v}
        check(f"{title}: the same {len(terminal['processes'])} processes still run", root and not lost, lost or "terminal is gone")
        text = read(title)
        if title.startswith("shell"):
            lines = [int(n) for n in re.findall(r"^line-(\d+)-end", text, re.M)]
            check(f"{title}: all {LINES} lines are there, once each", lines == list(range(1, LINES + 1)), f"{len(lines)} lines")
            check(f"{title}: what was typed before is there", all(word in text for word in terminal["typed"]), terminal["typed"])
            number = len(terminal["typed"]) + 1
            send(title, f"echo typed-{number}-$((1000+{number}))")
            time.sleep(1)
            terminal["typed"].append(f"typed-{number}-{1000 + number}")
            check(f"{title}: typing works", terminal["typed"][-1] in read(title))
        else:
            ticks = [int(n) for n in re.findall(r"^tick-(\d+)-end", text, re.M)]
            check(f"{title}: no number missing or twice", ticks and ticks == list(range(1, len(ticks) + 1)), ticks[:3] + ticks[-3:])
            check(f"{title}: went on printing", len(ticks) > terminal.get("ticks", 0), len(ticks))
            terminal["ticks"] = len(ticks)
    save()


def check_where_zmx_runs():
    """A signed Mac app starts terminals from a copy of its session host app; the update deletes the app itself."""
    for title, terminal in state["terminals"].items():
        zmx = [(p, v[1]) for p, v in terminal["processes"].items() if v[1].split("/")[-1] == "zmx"]
        check(f"{title}: its zmx is known", len(zmx) == 1, terminal["processes"])
        if MAC and zmx:
            print(f"      {title}: {zmx[0][1]}")
            check(f"{title}: its zmx runs outside the app", "/session-hosts.noindex/" in zmx[0][1], zmx[0][1])
    if MAC:
        print(f"      session host app in this build: {os.path.exists(app + '/Contents/Helpers/GhostexSessionHost.app')}")


if action == "start":
    if len(rest) != 3 or rest[1] != "--test-server":
        sys.exit(__doc__)
    if os.path.exists(state_file):
        sys.exit(f"{folder} is in use; run cleanup first or take a new folder")
    os.makedirs(folder + "/project", exist_ok=True)
    state = {"server": rest[2], "terminals": {}}
    if in_home("ghostex projects --json").returncode == 0:
        sys.exit(f"test server {rest[2]} still runs; `cargo xtask test-server stop {rest[2]}` first")
    put_in_place(rest[0])
    start_server()
    state["project"] = re.search(r"P[0-9a-z]{4}\b", ghostex(f"add-project {shlex.quote(folder + '/project')} --json")).group(0)
    new_terminal("shell", f"for i in $(seq 1 {LINES}); do echo line-$i-end; done")
    new_terminal("counter", COUNTER)
    time.sleep(3)
    remember_processes()
    save()
    check_all()
else:
    with open(state_file) as file:
        state = json.load(file)
    if action == "swap":
        if len(rest) != 1:
            sys.exit(__doc__)
        stop_server()
        put_in_place(rest[0])
        start_server()
        time.sleep(3)
        check_all()
        if "shell-new" not in state["terminals"]:
            # One started by the new build, so going back checks that direction too.
            new_terminal("shell-new", f"for i in $(seq 1 {LINES}); do echo line-$i-end; done")
            time.sleep(3)
            remember_processes()
            save()
    elif action == "check":
        check_all()
    elif action == "cleanup":
        for terminal in state["terminals"].values():
            ghostex(f"kill {terminal['ref']}")
        left = {t["zmx"] for t in state["terminals"].values()} & set(terminals())
        check("no terminal is left", not left, left)
        stop_server()
        if MAC:
            subprocess.run([LSREGISTER, "-u", app], capture_output=True)
        shutil.rmtree(app)
        os.remove(state_file)
        print(f"Then: cargo xtask test-server remove {state['server']}")
if action != "cleanup":
    with open(package + "/bin/gxserver", "rb") as file:
        print(f"      {ghostex('--version').strip()}, server {hashlib.sha256(file.read()).hexdigest()[:12]}")
    check_where_zmx_runs()
print("All good" if not failed else f"{len(failed)} failed")
sys.exit(1 if failed else 0)
