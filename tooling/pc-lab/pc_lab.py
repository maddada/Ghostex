#!/usr/bin/env python3
"""Times how the desktop app connects to other computers, on simulated networks.

Each computer is a set of Linux namespaces on this one: its own network, home folder, /tmp, sshd and
gxserver. The real app runs on a virtual screen in one more. Nothing here needs root, reaches the
internet, or can see the real home folder, screen, keys or sessions of whoever runs it.

  tooling/pc-lab/run.sh --app /opt/ghostex --case connect --runs 10 --out before.json

--app takes the folder of a built app (with Ghostex and gxserver/ in it), so the same script measures
a version from before a change and one with it. `run.sh --list` names the cases.
"""
import argparse, calendar, json, os, re, shutil, signal, subprocess, time

ROOT, HOME, UID = "/run/lab", os.environ.get("PC_LAB_HOME", ""), os.environ.get("PC_LAB_UID", "")
LOG = ".local/state/ghostex/logs/gpui-remote-gxserver-install-debug.log"


def sh(*command, check=True, **options):
    return subprocess.run(command, check=check, text=True, capture_output=True, **options).stdout


class Computer:
    """One computer: a holder process keeps its network and mounts, `run` starts things inside."""

    def __init__(self, name, number):
        self.name, self.address, self.link = name, f"10.9.0.{number}", f"to-{name}"
        self.home = f"{ROOT}/{name}/home"
        os.makedirs(self.home)
        self.holder = subprocess.Popen(["unshare", "-mn", "--propagation", "private", "sleep", "infinity"])
        while os.readlink(f"/proc/{self.holder.pid}/ns/net") == os.readlink("/proc/self/ns/net"):
            time.sleep(0.01)
        sh("ip", "link", "add", self.link, "type", "veth", "peer", "name", "eth0", "netns", str(self.holder.pid))
        sh("ip", "link", "set", self.link, "master", "br0", "up")
        self.inside(
            f"mount --bind {self.home} {HOME}; mount -t tmpfs t /tmp; chmod 1777 /tmp;"
            f"mkdir -p /run/user/{UID}; mount -t tmpfs t /run/user/{UID}; chmod 700 /run/user/{UID};"
            "[ ! -d /data ] || mount -t tmpfs t /data;"
            # ssh refuses the files there: in here they don't look like root's.
            "[ ! -d /etc/ssh/ssh_config.d ] || mount -t tmpfs t /etc/ssh/ssh_config.d;"
            "ip link set lo up; ip link set eth0 up;"
            f"ip addr add {self.address}/24 dev eth0; ip route add default via 10.9.0.254;"
            "echo 0 > /proc/sys/net/ipv4/ip_unprivileged_port_start"
        )

    def inside(self, script):
        return sh("nsenter", "-t", str(self.holder.pid), "-m", "-n", "sh", "-ec", script)

    def start(self, command, output=None, **env):
        """Starts `command` as the ordinary user, with nothing of the caller's environment."""
        clean = {
            "HOME": HOME, "USER": "lab", "SHELL": "/bin/bash", "LANG": "C.UTF-8",
            "PATH": "/usr/bin:/bin", "XDG_RUNTIME_DIR": f"/run/user/{UID}",
            "GHOSTEX_OWNER_KEYS_STORE": "file", "PULSE_SERVER": "/nonexistent", **env,
        }
        log = open(output or os.devnull, "ab")
        return subprocess.Popen(
            ["nsenter", "-t", str(self.holder.pid), "-m", "-n", f"--wd={HOME}",
             "unshare", "-U", f"--map-user={UID}", f"--map-group={UID}", *command],
            env=clean, stdin=subprocess.DEVNULL, stdout=log, stderr=log, start_new_session=True)

    def call(self, script, timeout=60):
        """What a shell on this computer says to `script`."""
        out = f"{ROOT}/{self.name}/call"
        open(out, "w").close()
        self.start(["bash", "-lc", script], out).wait(timeout)
        return open(out).read()

    def write(self, path, text, mode=0o600):
        path = f"{self.home}/{path}"
        os.makedirs(os.path.dirname(path), mode=0o700, exist_ok=True)
        with open(path, "w") as file:
            file.write(text)
        os.chmod(path, mode)

    def net(self, *netem):
        """What the way to and from this computer is like, half of it in each direction."""
        for where in (("tc",), ("nsenter", "-t", str(self.holder.pid), "-n", "tc")):
            device = self.link if len(where) == 1 else "eth0"
            sh(*where, "qdisc", "del", "dev", device, "root", check=False)
            if netem:
                sh(*where, "qdisc", "add", "dev", device, "root", "netem", "limit", "10000", *netem)


class Server(Computer):
    """A computer the app connects to."""

    def __init__(self, name, number, key):
        super().__init__(name, number)
        self.write(".ssh/authorized_keys", key)
        sh("ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-f", f"{self.home}/.ssh/host")
        self.write(".ssh/sshd_config", "\n".join([
            "Port 22", f"HostKey {HOME}/.ssh/host", "PidFile none", "UsePAM no", "StrictModes no",
            "PasswordAuthentication no", "Subsystem sftp internal-sftp", ""]))
        self.sshd = self.gxserver = None

    def on(self):
        self.sshd = self.start(["/usr/bin/sshd", "-D", "-e", "-f", f"{HOME}/.ssh/sshd_config"], f"{ROOT}/{self.name}/sshd")
        self.start_gxserver()

    def start_gxserver(self):
        self.call("/opt/ghostex/gxserver/bin/gxserver start")

    def stop_gxserver(self):
        self.call("/opt/ghostex/gxserver/bin/gxserver stop")

    def plug(self, there):
        sh("ip", "link", "set", self.link, "up" if there else "down")


class Desk(Computer):
    """The computer with the app."""

    def __init__(self):
        super().__init__("desk", 1)
        os.makedirs(f"{self.home}/.ssh", mode=0o700)
        sh("ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-f", f"{self.home}/.ssh/id_ed25519")
        self.key = open(f"{self.home}/.ssh/id_ed25519.pub").read()
        # The app calls ssh by its full path.
        self.inside(f"mount --bind {ROOT}/bin/ssh /usr/bin/ssh")
        self.app = self.screen = None
        self.read_to = 0

    def know(self, servers, **settings):
        self.write(".ssh/known_hosts", "".join(
            f"{one.address} {open(one.home + '/.ssh/host.pub').read()}" for one in servers))
        self.write(".config/ghostex/native-sidebar-settings.json", json.dumps({
            "remoteMachines": [{
                "id": f"remote-{one.name}", "name": one.name, "sshHost": one.address, "sshPort": 22,
                "sshUser": sh("id", "-un").strip() if UID == "0" else os.environ["PC_LAB_USER"],
                "transport": "ssh", "sshPasswordSaved": False} for one in servers], **settings}))

    def open_app(self):
        if not self.screen:
            self.screen = self.start(["Xvfb", ":99", "-screen", "0", "1280x800x24", "-nolisten", "tcp"])
            time.sleep(1)
        self.opened = time.time()
        self.app = self.start(["/opt/ghostex/Ghostex"], f"{ROOT}/desk/app", DISPLAY=":99",
                              VK_ICD_FILENAMES="/opt/ghostex/vk_swiftshader_icd.json")

    def close_app(self):
        # Its helpers too: the desk has no other programs than the app's and its own server's.
        os.killpg(self.app.pid, signal.SIGTERM)
        try:
            self.app.wait(15)
        except subprocess.TimeoutExpired:
            os.killpg(self.app.pid, signal.SIGKILL)
            self.app.wait()

    def events(self):
        """(seconds, event, computer, details) for every line the app wrote about its links."""
        found = []
        try:
            lines = open(f"{self.home}/{LOG}", errors="ignore").readlines()
        except FileNotFoundError:
            return found
        for line in lines:
            at = re.match(r"\[(\d+-\d+-\d+ \d+:\d+:\d+)(\.\d+) \+0000\] (\{.*)", line)
            if at:
                said = json.loads(at[3])
                when = calendar.timegm(time.strptime(at[1], "%Y-%m-%d %H:%M:%S")) + float(at[2])
                details = said.get("details", {})
                found.append((when, said["event"].split(".")[-1], details.get("machineId", "")[7:], details))
        return found

    def wait_for(self, event, name, since, timeout=90):
        """Seconds from `since` until the app wrote `event` about computer `name`, or None."""
        until = time.time() + timeout
        while time.time() < until:
            for when, what, who, details in self.events():
                if when >= since and what == event and who == name:
                    return when - since, details
            time.sleep(0.02)
        return None, {}

    def wait_back(self, pc, healed, timeout=150):
        """How long after `healed` the app's link to `pc` was usable again: the first answer through
        one of its tunnels after which every request for the next 3 seconds was answered too."""
        asked = f"{ROOT}/desk/asked"
        open(asked, "w").close()
        os.chmod(asked, 0o666)
        asking = self.start(["python3", "-I", f"{ROOT}/bin/ask", asked, pc.address])
        try:
            while time.time() < healed + timeout:
                time.sleep(0.1)
                lines = [line.split() for line in open(asked).read().split("\n")[:-1]]
                tries = sorted(tuple(map(float, line)) for line in lines if len(line) == 3)
                begun = {float(line[0]) for line in lines if len(line) == 1}
                bad = max((start for start, _, fine in tries if not fine), default=0)
                good = [end for start, end, fine in tries if fine and start > bad]
                if not good or max(begun) <= min(good) + 3:
                    continue
                # A try that is still under way may fail yet.
                if not any(start <= min(good) + 3 for start in begun - {start for start, _, _ in tries}):
                    return max(0.0, min(good) - healed)
        finally:
            os.killpg(asking.pid, signal.SIGKILL)
        return None

    def why_ended(self, name, since):
        return next((said.get("reason") for when, what, who, said in self.events()
                     if who == name and when >= since and what == "linkEnded"), None)

    def move(self):
        """Another address on the same network, and nothing left of the old one."""
        old = self.address
        self.address = f"10.9.0.{3 - int(old.rsplit('.')[-1])}"
        self.inside(f"ip addr del {old}/24 dev eth0; ip addr add {self.address}/24 dev eth0;"
                    "ip route replace default via 10.9.0.254")

    def freeze(self, still):
        """Stops every program here, or lets them go on: to them that is what a sleep looks like.
        Unlike in a real one, the kernel's own TCP timers run on."""
        here = os.readlink(f"/proc/{self.holder.pid}/ns/net")
        for pid in filter(str.isdigit, os.listdir("/proc")):
            try:
                if int(pid) != self.holder.pid and os.readlink(f"/proc/{pid}/ns/net") == here:
                    os.kill(int(pid), signal.SIGSTOP if still else signal.SIGCONT)
            except (FileNotFoundError, ProcessLookupError):
                pass

    def logins(self, since, name):
        """The ssh programs the app started for a computer: (start, end, what for)."""
        found = []
        for line in open(f"{ROOT}/ssh.log"):
            start, end, address, what = line.rstrip("\n").split("\t")
            if address == name.address and float(start) >= since:
                found.append((round(float(start) - since, 2), round(float(end) - float(start), 2), what))
        return sorted(found)


# Stands in for ssh on the desk, before and after a change alike: it writes down when each
# one ran and for which computer, and runs the real one.
SSH_NOTE = f"""#!/usr/bin/python3 -I
import os, re, signal, subprocess, sys, time
start, args = time.time(), sys.argv[1:]
said = " ".join(args)
with open("{ROOT}/ssh-args", "a") as log:
    log.write(repr(args) + "\\n")
at = re.search(r"10\\.9\\.0\\.\\d+", said)
what = ("tunnel" if " -L " in said else "back tunnel" if " -R " in said else "master" if "ControlMaster=yes" in said
        else "check" if " -O " in said else "version" if said == "-V" else "command")
def note(end):
    with open("{ROOT}/ssh.log", "a") as log:
        log.write(f"{{start}}\\t{{end}}\\t{{at[0] if at else ''}}\\t{{what}}\\n")
if "tunnel" in what:
    # It stays up, so only its start says something. The same process from here on: the app ends a
    # tunnel with a kill, which would end only this script and leave the real one answering.
    note(start)
    os.execv("{ROOT}/bin/ssh-real", ["ssh", *args])
child = subprocess.Popen(["{ROOT}/bin/ssh-real", *args])
for one in (signal.SIGTERM, signal.SIGINT, signal.SIGHUP):
    signal.signal(one, lambda number, _: child.send_signal(number))
code = child.wait()
note(time.time())
sys.exit(code if code >= 0 else 128 - code)
"""

# Asks for the open health answer through every tunnel the app has to one computer, ten times a
# second, and writes down when each question began and what came of it.
ASK_LIMIT = 2
ASK = f"""import ast, re, socket, sys, threading, time
to = re.compile(r"(?<![\\d.])" + re.escape(sys.argv[2]) + r"(?![\\d.])")
def say(line):
    with open(sys.argv[1], "a") as said:
        said.write(line + "\\n")
def ports():
    named = set()
    for line in open("{ROOT}/ssh-args"):
        args = ast.literal_eval(line)
        if "-L" in args and to.search(" ".join(args)):
            named.add(int(args[args.index("-L") + 1].split(":")[1]))
    up = {{int(line.split()[1].split(":")[1], 16) for line in open("/proc/net/tcp") if " 0A " in line}}
    return named & up
def ask(start):
    fine = 0
    for port in ports():
        try:
            with socket.create_connection(("127.0.0.1", port), {ASK_LIMIT}) as link:
                link.settimeout({ASK_LIMIT})
                link.sendall(b"GET /api/health HTTP/1.1\\r\\nHost: 127.0.0.1\\r\\nConnection: close\\r\\n\\r\\n")
                fine = fine or int(link.recv(99).startswith(b"HTTP/1.1 200"))
        except OSError:
            pass
    say(f"{{start}} {{time.time()}} {{fine}}")
while True:
    start = time.time()
    say(f"{{start}}")
    threading.Thread(target=ask, args=(start,), daemon=True).start()
    time.sleep(0.1)
"""

NETS = {
    "home": ("delay", "2ms"),
    "far": ("delay", "50ms"),
    "slow": ("delay", "150ms", "10ms"),
    "lossy": ("delay", "50ms", "10ms", "loss", "5%"),
}


def quantile(values, part):
    values = sorted(values)
    return values[min(len(values) - 1, int(len(values) * part))] if values else None


def case_connect(lab, runs):
    """The app starts with one computer in its settings: until that one is connected."""
    for net, how in NETS.items():
        times = []
        lab.pcs[0].net(*how)
        for _ in range(runs):
            lab.desk.open_app()
            took, details = lab.desk.wait_for("connectFinished", lab.pcs[0].name, lab.desk.opened)
            began, _ = lab.desk.wait_for("connectStarted", lab.pcs[0].name, lab.desk.opened, 1)
            times.append(took - began if took and began else None)
            lab.note(net, times[-1], details, lab.desk.logins(lab.desk.opened, lab.pcs[0]))
            lab.desk.close_app()
        lab.result(f"connect, {net}", times)


def back_after(lab, runs, title, harm, heal, aways):
    """`harm`s a connected computer and `heal`s it some seconds later: from then until it is back."""
    pc = lab.pcs[0]
    for net, how in NETS.items():
        pc.net(*how)
        times, ended = [], []
        lab.desk.open_app()
        lab.desk.wait_for("connectFinished", pc.name, lab.desk.opened)
        for run in range(runs):
            time.sleep(6)
            harmed = time.time()
            harm(pc)
            time.sleep(max(0, harmed + aways[run % len(aways)] - time.time()))
            heal(pc)
            healed = time.time()
            took = lab.desk.wait_back(pc, healed)
            reason = lab.desk.why_ended(pc.name, harmed)
            times.append(took)
            ended.append(reason)
            lab.note(net, took, {"away": round(healed - harmed, 2), "ended": reason},
                     lab.desk.logins(harmed, pc))
        lab.desk.close_app()
        lab.result(f"{title}, {net}", times, ended=sorted({str(one) for one in ended}))


def case_restart(lab, runs):
    """The other computer's gxserver is gone for one to ten seconds, as in an update there."""
    back_after(lab, runs, "gxserver restart", Server.stop_gxserver, Server.start_gxserver, [1, 2, 4, 7, 10])


def case_unplugged(lab, runs):
    """The other computer has no network for a while."""
    back_after(lab, runs, "unplugged", lambda pc: pc.plug(False), lambda pc: pc.plug(True), [10, 60, 90])


def case_moved(lab, runs):
    """This computer gets another address, as on another Wi-Fi: every open connection is dead."""
    back_after(lab, runs, "new address", lambda pc: lab.desk.move(), lambda pc: None, [0])


def case_slept(lab, runs):
    """This computer sleeps for a while and wakes on the same network."""
    back_after(lab, runs, "sleep", lambda pc: lab.desk.freeze(True), lambda pc: lab.desk.freeze(False), [20, 60])


def case_slept_moved(lab, runs):
    """This computer sleeps and wakes on another network, as a laptop taken along."""
    def wake(pc):
        lab.desk.move()
        lab.desk.freeze(False)
    back_after(lab, runs, "sleep, new address", lambda pc: lab.desk.freeze(True), wake, [20, 60])


def case_four(lab, runs):
    """The app starts with four computers, one of them off: until the last of the others is connected."""
    dead, others = lab.pcs[-1], lab.pcs[:-1]
    if len(lab.pcs) < 4:
        return print("four: needs --computers 4", flush=True)
    dead.plug(False)
    for net, how in NETS.items():
        times = []
        for pc in others:
            pc.net(*how)
        for _ in range(runs):
            lab.desk.open_app()
            began, _ = lab.desk.wait_for("connectStarted", others[0].name, lab.desk.opened)
            each = [lab.desk.wait_for("connectFinished", pc.name, lab.desk.opened)[0] for pc in others]
            times.append(None if None in each else max(each) - began)
            lab.note(net, times[-1], {"each": [one and round(one - began, 2) for one in each]}, [])
            lab.desk.close_app()
        lab.result(f"four computers, one off, {net}", times)
    dead.plug(True)


CASES = {name[5:]: made for name, made in globals().items() if name.startswith("case_")}


class Lab:
    def __init__(self, args):
        self.results, self.notes, self.args = {}, [], args
        os.makedirs(f"{ROOT}/bin")
        shutil.copy("/usr/bin/ssh", f"{ROOT}/bin/ssh-real")
        with open(f"{ROOT}/bin/ssh", "w") as file:
            file.write(SSH_NOTE)
        os.chmod(f"{ROOT}/bin/ssh", 0o755)
        with open(f"{ROOT}/bin/ask", "w") as file:
            file.write(ASK)
        open(f"{ROOT}/ssh.log", "w").close()
        sh("ip", "link", "set", "lo", "up")
        sh("ip", "link", "add", "br0", "type", "bridge")
        sh("ip", "addr", "add", "10.9.0.254/24", "dev", "br0")
        sh("ip", "link", "set", "br0", "up")
        self.desk = Desk()
        self.pcs = [Server(f"pc{n}", 10 + n, self.desk.key) for n in range(1, args.computers + 1)]
        for pc in self.pcs:
            pc.on()
        self.desk.know(self.pcs)

    def note(self, net, took, details, logins):
        self.notes.append({"net": net, "took": took, "details": details, "logins": logins})
        print(f"  {net}: {took if took is None else round(took, 2)} s  {json.dumps(details)[:160]}  {logins}", flush=True)

    def result(self, name, times, **more):
        good = [one for one in times if one is not None]
        self.results[name] = {"runs": len(times), "never": len(times) - len(good), "median": quantile(good, 0.5),
                              "slowest5": quantile(good, 0.95), "times": times, **more}
        print(name, {k: v for k, v in self.results[name].items() if k != "times"}, flush=True)
        with open(self.args.out, "w") as file:
            json.dump({"app": self.args.app, "results": self.results, "notes": self.notes}, file, indent=1)


def main():
    parse = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parse.add_argument("--app", default="/opt/ghostex")
    parse.add_argument("--case", action="append", choices=sorted(CASES), help="default: all")
    parse.add_argument("--runs", type=int, default=10)
    parse.add_argument("--computers", type=int, default=1)
    parse.add_argument("--net", action="append", choices=sorted(NETS), help="default: all")
    parse.add_argument("--out", required=True)
    parse.add_argument("--hold", type=int, default=0, help="stay open this many seconds at the end, to look inside")
    parse.add_argument("--keep", help="copy the computers' logs to this folder at the end")
    args = parse.parse_args()
    for net in [one for one in NETS if args.net and one not in args.net]:
        del NETS[net]
    lab = Lab(args)
    try:
        for case in args.case or CASES:
            CASES[case](lab, args.runs)
        time.sleep(args.hold)
    finally:
        if args.keep:
            sh("sh", "-c", f"mkdir -p {args.keep}; cp {ROOT}/ssh.log {ROOT}/ssh-args {ROOT}/desk/app {args.keep}/;"
               f"cp -r {ROOT}/desk/home/.local/state/ghostex/logs {args.keep}/logs;"
               f"for i in {ROOT}/pc*; do cp $i/sshd {args.keep}/sshd-$(basename $i); done", check=False)


if __name__ == "__main__":
    main()
