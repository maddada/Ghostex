//! Stop in the Dev servers list: which server it may end, and how.
//!
//! CDXC:Resources 2027-01-02 DECISION:
//! User (Q4359): "offer a separate Force stop choice after five seconds — NEVER force stop automatically." This replaces automatic escalation, including when Windows cannot ask a console program to close.
//! User (issue #3692, "build both"): Stop asks first, asks the server to close before it forces it, looks again who has the port at the moment of the click, and never ends a system program, Ghostex itself or an agent.
//! The server is the process the row was drawn from, known by its pid and its start, so a pid the system gave to another program since is left alone. Only it and the workers that share its port are ended, never what else hangs below it: `vite --open` starts the user's own web browser as its child.
//! SEE-ALSO: helpers/dev_servers.rs (the list), window/remote_sites.rs (the button and its question), packages/paths/src/agent_programs.rs (the agents' programs).

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::time::{Duration, Instant};

use crate::app::helpers::dev_servers::*;
use crate::app::helpers::os_cli::process_and_constants::*;
use crate::app::helpers::titlebar::resource_monitor::*;
use crate::app::model::titlebar_panels::*;
#[cfg(target_os = "windows")]
use crate::windows_terminal_backend;

/// How long a server gets to close by itself before Force stop is offered.
pub(crate) const DEV_SERVER_CLOSE_SECONDS: u64 = 5;
const POLL: Duration = Duration::from_millis(100);
/// A tool that runs the server again (nodemon, pm2) does so within this time.
const COMES_BACK_WITHIN: Duration = Duration::from_millis(800);

/// The process behind a row of this computer, for its Stop button.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct LocalDevServer {
    pid: u32,
    started: String,
    /// Why it has no Stop.
    pub(crate) kept: Option<KeptServer>,
}

/// A server Stop never ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum KeptServer {
    Ghostex,
    Agent,
    System,
}

impl KeptServer {
    /// On its row, in place of a Stop.
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Ghostex => ghostex_i18n::tr("Used by Ghostex"),
            Self::Agent => ghostex_i18n::tr("Used by an agent"),
            Self::System => ghostex_i18n::tr("Part of the system"),
        }
    }
    pub(crate) fn reason(self) -> &'static str {
        match self {
            Self::Ghostex => {
                ghostex_i18n::tr("Ghostex needs this one, so it can't be stopped here.")
            }
            Self::Agent => {
                ghostex_i18n::tr("An agent needs this one, so it can't be stopped here.")
            }
            Self::System => {
                ghostex_i18n::tr("This one belongs to the system, so it can't be stopped here.")
            }
        }
    }
}

/// What tells one process from a later one with the same pid, and whose it is.
#[derive(Clone, Debug, PartialEq, Eq)]
struct ProcessFacts {
    started: String,
    own: bool,
}

/// Every process by its pid, read once for a whole scan.
pub(crate) struct ProcessTable {
    by_pid: HashMap<u32, GpuiNativeResourceProcess>,
    /// The app, gxserver, the sessions' clients, and what they were started from.
    ghostex: HashSet<u32>,
}

impl ProcessTable {
    pub(crate) fn read() -> Self {
        Self::new(gpui_list_native_processes())
    }

    fn new(processes: Vec<GpuiNativeResourceProcess>) -> Self {
        let ghostex = gpui_native_resource_protected_pids(&processes);
        let by_pid = processes.into_iter().map(|process| (process.pid, process));
        Self {
            by_pid: by_pid.collect(),
            ghostex,
        }
    }

    /// The command line of `pid`, empty when it is gone.
    pub(crate) fn command(&self, pid: u32) -> &str {
        self.by_pid
            .get(&pid)
            .map_or("", |process| process.command.as_str())
    }

    /// `pid` and what it was started from, nearest first.
    fn line(&self, pid: u32) -> Vec<&GpuiNativeResourceProcess> {
        let mut line: Vec<&GpuiNativeResourceProcess> = Vec::new();
        let mut next = self.by_pid.get(&pid);
        while let Some(process) = next
            && !line.iter().any(|seen| seen.pid == process.pid)
        {
            line.push(process);
            next = self
                .by_pid
                .get(&process.ppid)
                .filter(|parent| parent.system_pid > 1);
        }
        line
    }

    /// Why Stop leaves the server `pid` alone. `folder` is where it runs.
    fn kept(&self, pid: u32, folder: Option<&Path>, own: bool) -> Option<KeptServer> {
        let line = self.line(pid);
        let server = line.first()?;
        if self.ghostex.contains(&pid)
            || gpui_native_resource_is_app_bundle_process(server)
            || is_code_editor(&server.command)
            || in_extension_folder(&server.command)
            || folder.is_some_and(|folder| in_extension_folder(&folder.to_string_lossy()))
        {
            return Some(KeptServer::Ghostex);
        }
        if runs_agent(&server.command) {
            return Some(KeptServer::Agent);
        }
        if !own || in_system_folder(&server.command) && !line.iter().any(|one| is_shell(one)) {
            return Some(KeptServer::System);
        }
        for (at, starter) in line.iter().enumerate().skip(1) {
            let started = &line[..at];
            if runs_agent(&starter.command) {
                // What a chat runs for the user goes through a shell, its own tools do not, or
                // through the one of `npx`, which is not the agent's own child.
                let command = started
                    .iter()
                    .rev()
                    .find(|process| !is_sandbox(process))
                    .is_some_and(|process| is_shell(process) && !is_tool_server(&process.command));
                return (!command || is_tool_server(&server.command)).then_some(KeptServer::Agent);
            }
            // A terminal of Ghostex's: what runs in it is the user's.
            if is_terminal_host(starter) {
                return None;
            }
            if gpui_native_resource_is_gxserver_process(starter) {
                return Some(KeptServer::Ghostex);
            }
            // The Code view has terminals of its own, and so has the app.
            if is_code_editor(&starter.command)
                || gpui_native_resource_is_app_shell_process(starter)
            {
                let terminal = started.iter().any(|process| is_shell(process));
                return (!terminal).then_some(KeptServer::Ghostex);
            }
        }
        None
    }
}

/// The processes of these rows with their Stop, by pid. One that is gone again is not in it.
pub(crate) fn local_dev_server_processes(
    table: &ProcessTable,
    pids: &[u32],
    folders: &HashMap<u32, std::path::PathBuf>,
) -> HashMap<u32, LocalDevServer> {
    let facts = read_process_facts(pids);
    facts
        .into_iter()
        .filter(|(pid, _)| table.by_pid.contains_key(pid))
        .map(|(pid, facts)| {
            let folder = folders.get(&pid).map(std::path::PathBuf::as_path);
            let server = LocalDevServer {
                pid,
                kept: table.kept(pid, folder, facts.own),
                started: facts.started,
            };
            (pid, server)
        })
        .collect()
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum StopRequest {
    Graceful,
    Force,
}

pub(crate) enum StopOutcome {
    Stopped,
    StillRunning,
}

/// Each click checks the original server and its current port holders again.
pub(crate) fn stop_local_dev_server(
    server: &LocalDevServer,
    port: u16,
    request: StopRequest,
) -> Result<StopOutcome, String> {
    let holders = port_holders(port)?;
    if holders.is_empty() {
        return Ok(StopOutcome::Stopped);
    }
    let facts = read_process_facts(&holders);
    if facts.get(&server.pid).map(|facts| &facts.started) != Some(&server.started) {
        return Err(ghostex_i18n::tr_args(
            "Another program has port {port} now, so nothing was stopped.",
            &[("port", &port.to_string())],
        ));
    }
    let table = ProcessTable::read();
    // A server with workers (gunicorn, a Node cluster) shares its port with them, and starts a new
    // one for each that ends, so the one that started them is asked.
    let main = table
        .line(server.pid)
        .iter()
        .map(|process| process.pid)
        .take_while(|pid| holders.contains(pid))
        .last()
        .unwrap_or(server.pid);
    let family = holders
        .iter()
        .copied()
        .filter(|pid| table.line(*pid).iter().any(|process| process.pid == main))
        .filter_map(|pid| Some((pid, facts.get(&pid)?.clone())))
        .collect::<Vec<_>>();
    for (pid, facts) in &family {
        if let Some(kept) = table.kept(*pid, None, facts.own) {
            return Err(kept.reason().to_string());
        }
    }
    if !family.iter().any(|(pid, _)| *pid == main) {
        return Err(ghostex_i18n::tr("It couldn't be read, so nothing was stopped.").to_string());
    }
    match request {
        StopRequest::Graceful => {
            end_processes(&[main], false)?;
            wait_until_gone(&family, Duration::from_secs(DEV_SERVER_CLOSE_SECONDS));
            if !still_there(&family).is_empty() {
                return Ok(StopOutcome::StillRunning);
            }
        }
        StopRequest::Force => {
            let left = still_there(&family);
            if !left.is_empty() {
                end_processes(&left, true)?;
                wait_until_gone(&family, Duration::from_secs(2));
            }
            if !still_there(&family).is_empty() {
                return Err(ghostex_i18n::tr("It is still running.").to_string());
            }
        }
    }
    std::thread::sleep(COMES_BACK_WITHIN);
    let again = dev_server_holders(port)?;
    if again.iter().any(|pid| !holders.contains(pid)) {
        return Err(ghostex_i18n::tr(
            "It stopped, but the tool that runs it started it again. Stop that tool in its terminal.",
        )
        .to_string());
    }
    Ok(StopOutcome::Stopped)
}

/// Those of `family` that still run.
fn still_there(family: &[(u32, ProcessFacts)]) -> Vec<u32> {
    let pids = family.iter().map(|(pid, _)| *pid).collect::<Vec<_>>();
    let now = read_process_facts(&pids);
    family
        .iter()
        .filter(|(pid, facts)| now.get(pid).is_some_and(|now| now.started == facts.started))
        .map(|(pid, _)| *pid)
        .collect()
}

fn wait_until_gone(family: &[(u32, ProcessFacts)], longest: Duration) {
    let deadline = Instant::now() + longest;
    while Instant::now() < deadline && !still_there(family).is_empty() {
        std::thread::sleep(POLL);
    }
}

/// The file name of a program without its folder and ending, in lower case.
fn program_name(path: &str) -> String {
    let path = path.trim_matches(['"', '\'']).to_ascii_lowercase();
    let name = path.rsplit(['/', '\\']).next().unwrap_or_default();
    [".exe", ".js", ".mjs", ".cjs", ".cmd", ".ps1", ".ts", ".py"]
        .iter()
        .find_map(|ending| name.strip_suffix(ending))
        .unwrap_or(name)
        // A login shell.
        .trim_start_matches('-')
        .to_string()
}

/// Whether this command line is an agent, by itself or run by Node, Bun or Python.
fn runs_agent(command: &str) -> bool {
    let command = command.replace('\\', "/");
    if command.contains("/cursor-agent/versions/") || command.contains("import hermes_bootstrap") {
        return true;
    }
    let mut words = command.split_whitespace();
    let Some(first) = words.next() else {
        return false;
    };
    let is_agent = |word: &str| {
        let name = program_name(word);
        ghostex_paths::agent_programs::agent_of_program(&name).is_some()
            || matches!(name.as_str(), "gemini" | "antigravity")
    };
    let name = program_name(first);
    let runs_scripts = matches!(name.as_str(), "node" | "bun" | "deno" | "env" | "uv")
        || name.starts_with("python")
        // `C:/Program Files/nodejs/node.exe` is two words.
        || first.ends_with(":/Program");
    is_agent(first)
        || runs_scripts
            && words
                .filter(|word| !word.starts_with('-'))
                .take(3)
                .any(is_agent)
}

fn is_shell(process: &GpuiNativeResourceProcess) -> bool {
    let first = process.command.split_whitespace().next();
    first.is_some_and(|first| {
        matches!(
            program_name(first).as_str(),
            "sh" | "bash" | "zsh" | "fish" | "dash" | "ksh" | "nu" | "cmd" | "powershell" | "pwsh"
        )
    }) || process
        .command
        .to_ascii_lowercase()
        .contains("\\powershell\\7\\pwsh.exe")
}

/// Codex and others run a chat's commands inside one of these.
fn is_sandbox(process: &GpuiNativeResourceProcess) -> bool {
    let first = process.command.split_whitespace().next();
    first.is_some_and(|first| {
        matches!(
            program_name(first).as_str(),
            "bwrap" | "codex-linux-sandbox" | "sandbox-exec"
        )
    })
}

/// A tool server of an agent (MCP), by the names they go by.
fn is_tool_server(command: &str) -> bool {
    let command = command.to_ascii_lowercase();
    command.contains("mcp") || command.contains("modelcontextprotocol")
}

/// The process a session's terminal runs in.
fn is_terminal_host(process: &GpuiNativeResourceProcess) -> bool {
    let mut words = process.command.split_whitespace();
    let program = words.next().map(program_name);
    matches!(program.as_deref(), Some("zmx" | "wmx")) && words.next() == Some("run")
}

/// The Code view's own server (code-server).
fn is_code_editor(command: &str) -> bool {
    command.replace('\\', "/").contains("/out/node/entry.js")
}

/// Where gxserver keeps installed extensions; one whose gxserver ended runs on without it.
fn in_extension_folder(path: &str) -> bool {
    path.replace('\\', "/").contains("/extensions/installed/")
}

/// Whether the program, or the script it runs, came with the system.
fn in_system_folder(command: &str) -> bool {
    let command = command.replace('\\', "/").to_ascii_lowercase();
    let own = ["/system/", "/usr/libexec/", "/usr/sbin/", "c:/windows/"];
    if own.iter().any(|folder| command.starts_with(folder)) {
        return true;
    }
    let folders = ["/system/", "/usr/", "/lib/"];
    let script = command
        .split_whitespace()
        .skip(1)
        .find(|word| !word.starts_with('-'));
    script.is_some_and(|script| {
        !script.starts_with("/usr/local/")
            && folders.iter().any(|folder| script.starts_with(folder))
    })
}

#[cfg(target_os = "linux")]
fn read_process_facts(pids: &[u32]) -> HashMap<u32, ProcessFacts> {
    use std::os::unix::fs::MetadataExt as _;
    let own = unsafe { libc::geteuid() };
    pids.iter()
        .filter_map(|pid| {
            let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
            let user = std::fs::metadata(format!("/proc/{pid}")).ok()?.uid();
            // After the name, which can have spaces: the state first, the start twentieth.
            let mut fields = stat.rsplit_once(") ")?.1.split(' ');
            // Ended, and only its parent has not looked yet.
            if matches!(fields.next()?, "Z" | "X") {
                return None;
            }
            let started = fields.nth(18)?.to_string();
            let own = user == own;
            Some((*pid, ProcessFacts { started, own }))
        })
        .collect()
}

#[cfg(target_os = "macos")]
fn read_process_facts(pids: &[u32]) -> HashMap<u32, ProcessFacts> {
    if pids.is_empty() {
        return HashMap::new();
    }
    let own = unsafe { libc::geteuid() };
    let list = pids.iter().map(u32::to_string).collect::<Vec<_>>();
    let output = std::process::Command::new("/bin/ps")
        .env("LC_ALL", "C")
        .args(["-o", "pid=,uid=,state=,lstart=", "-p", &list.join(",")])
        .output();
    let output = output.map(|output| output.stdout).unwrap_or_default();
    String::from_utf8_lossy(&output)
        .lines()
        .filter_map(|line| {
            let mut words = line.split_whitespace();
            let pid = words.next()?.parse().ok()?;
            let own = words.next()?.parse::<u32>().ok()? == own;
            if words.next()?.starts_with('Z') {
                return None;
            }
            let started = words.collect::<Vec<_>>().join(" ");
            Some((pid, ProcessFacts { started, own }))
        })
        .collect()
}

#[cfg(target_os = "windows")]
fn read_process_facts(pids: &[u32]) -> HashMap<u32, ProcessFacts> {
    use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};

    let (native, linux): (Vec<u32>, Vec<u32>) = pids
        .iter()
        .partition(|pid| **pid & WINDOWS_PROCESS_ID_BIT != 0);
    let mut facts = HashMap::new();
    if !native.is_empty()
        && let Ok(mut system) = System::new()
    {
        let ids = native
            .iter()
            .map(|pid| Pid::from_u32(pid & !WINDOWS_PROCESS_ID_BIT))
            .collect::<Vec<_>>();
        system.refresh_processes_specifics(
            ProcessesToUpdate::Some(&ids),
            true,
            ProcessRefreshKind::nothing(),
        );
        let own = windows_session_id(std::process::id());
        for id in ids {
            let Some(process) = system.process(id) else {
                continue;
            };
            facts.insert(
                id.as_u32() | WINDOWS_PROCESS_ID_BIT,
                ProcessFacts {
                    started: process.start_time().to_string(),
                    // A service runs in another session than the user's programs.
                    own: own.is_some() && windows_session_id(id.as_u32()) == own,
                },
            );
        }
    }
    let wsl = windows_terminal_backend::dev_server_process_facts(&linux).unwrap_or_default();
    facts.extend(wsl.lines().filter_map(|line| {
        let mut words = line.split_whitespace();
        let pid = words.next()?.parse().ok()?;
        let own = words.next()? == "own";
        let started = words.next()?.to_string();
        Some((pid, ProcessFacts { started, own }))
    }));
    facts
}

fn another_users() -> String {
    ghostex_i18n::tr("It belongs to another user, so Ghostex can't stop it.").to_string()
}

/// Asks `pids` to close, or ends them on an explicit Force stop.
#[cfg(not(target_os = "windows"))]
fn end_processes(pids: &[u32], force: bool) -> Result<(), String> {
    let signal = if force { libc::SIGKILL } else { libc::SIGTERM };
    for &pid in pids {
        if unsafe { libc::kill(pid as libc::pid_t, signal) } != 0
            && std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
        {
            return Err(another_users());
        }
    }
    Ok(())
}

/// Windows has no way to ask a console program alone: Ctrl+C reaches everything in its terminal,
/// the agent there too. `taskkill` without `/F` asks a program with a window, and says no for the
/// others. Either way the user gets the same wait and the same choice.
#[cfg(target_os = "windows")]
fn end_processes(pids: &[u32], force: bool) -> Result<(), String> {
    use std::os::windows::process::CommandExt as _;
    use windows_sys::Win32::Foundation::{CloseHandle, ERROR_ACCESS_DENIED, GetLastError};
    use windows_sys::Win32::System::Threading::{
        CREATE_NO_WINDOW, OpenProcess, PROCESS_TERMINATE, TerminateProcess,
    };

    let (native, linux): (Vec<u32>, Vec<u32>) = pids
        .iter()
        .partition(|pid| **pid & WINDOWS_PROCESS_ID_BIT != 0);
    for pid in native.iter().map(|pid| pid & !WINDOWS_PROCESS_ID_BIT) {
        if !force {
            let _ = std::process::Command::new("taskkill.exe")
                .args(["/PID", &pid.to_string()])
                .creation_flags(CREATE_NO_WINDOW)
                .output();
            continue;
        }
        let process = unsafe { OpenProcess(PROCESS_TERMINATE, 0, pid) };
        let ended = !process.is_null() && unsafe { TerminateProcess(process, 1) } != 0;
        let denied = !ended && unsafe { GetLastError() } == ERROR_ACCESS_DENIED;
        if !process.is_null() {
            unsafe { CloseHandle(process) };
        }
        if denied {
            return Err(another_users());
        }
    }
    if !linux.is_empty() && !windows_terminal_backend::signal_dev_server(&linux, force) {
        return Err(another_users());
    }
    Ok(())
}

#[cfg(target_os = "windows")]
fn windows_session_id(pid: u32) -> Option<u32> {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn ProcessIdToSessionId(pid: u32, session_id: *mut u32) -> i32;
    }
    let mut session_id = 0u32;
    (unsafe { ProcessIdToSessionId(pid, &mut session_id) } != 0).then_some(session_id)
}

#[cfg(all(test, not(target_os = "windows")))]
mod tests {
    use super::*;

    const SERVER: u32 = 100;

    /// A server and what it was started from, nearest first; the last one has no parent here.
    fn kept(commands: &[&str]) -> Option<KeptServer> {
        kept_of(commands, true)
    }

    fn kept_of(commands: &[&str], own: bool) -> Option<KeptServer> {
        let processes = (SERVER..)
            .zip(commands)
            .map(|(pid, command)| GpuiNativeResourceProcess {
                command: command.to_string(),
                cpu: 0.0,
                pid,
                ppid: pid + 1,
                memory_mb: 0.0,
                system_pid: pid,
            })
            .collect();
        ProcessTable::new(processes).kept(SERVER, None, own)
    }

    const VITE: &str = "node /home/me/shop/node_modules/.bin/vite";
    const TERMINAL: &str = "/opt/ghostex/bin/zmx run g-shop-1 -- zsh";
    const GXSERVER: &str = "/opt/ghostex/gxserver/bin/gxserver";

    #[test]
    fn a_server_of_the_users_can_be_stopped() {
        assert_eq!(kept(&[VITE]), None);
        assert_eq!(
            kept(&[VITE, "npm run dev", "-zsh", TERMINAL, GXSERVER]),
            None
        );
        assert_eq!(kept(&["/usr/bin/python3 -m http.server 8000"]), None);
        assert_eq!(
            kept(&["/usr/bin/python3 /usr/bin/flask run", "-bash"]),
            None
        );
    }

    #[test]
    fn a_server_a_chat_started_can_be_stopped() {
        for agent in ["claude --resume x", "node /usr/lib/node_modules/.bin/codex"] {
            let shell = "/bin/bash -c npm run dev";
            assert_eq!(kept(&[VITE, "npm run dev", shell, agent, GXSERVER]), None);
        }
        let sandbox = "codex-linux-sandbox --cwd /home/me/shop";
        assert_eq!(kept(&[VITE, "bash -lc vite", sandbox, "codex"]), None);
    }

    #[test]
    fn an_agent_is_never_stopped() {
        for agent in [
            "bun /home/me/.bun/bin/opencode serve --port 4096",
            "node --max-old-space-size=8192 /home/me/.local/bin/claude",
            "python3 /home/me/.hermes/bin/hermes gateway",
            "/home/me/.local/share/cursor-agent/versions/1/node /x/index.js",
        ] {
            assert_eq!(kept(&[agent, "-zsh", TERMINAL]), Some(KeptServer::Agent));
        }
    }

    #[test]
    fn a_tool_of_an_agent_is_never_stopped() {
        let tool = "node /home/me/tools/notes/server.js";
        let agent = Some(KeptServer::Agent);
        assert_eq!(kept(&[tool, "claude"]), agent);
        assert_eq!(
            kept(&[tool, "sh -c notes", "npm exec notes", "claude"]),
            agent
        );
        assert_eq!(kept(&["node /x/notes-mcp.js", "sh -c x", "codex"]), agent);
    }

    #[test]
    fn ghostex_is_never_stopped() {
        let ghostex = Some(KeptServer::Ghostex);
        assert_eq!(kept(&["node /srv/server.js", "sh -c x", GXSERVER]), ghostex);
        let extension = "node /home/me/.ghostex/extensions/installed/notes/server.js";
        assert_eq!(kept(&[extension]), ghostex);
        let editor = "/home/me/.ghostex/node /home/me/code-server/out/node/entry.js";
        assert_eq!(kept(&[editor]), ghostex);
        assert_eq!(kept(&["node /x/extensionHost.js", editor]), ghostex);
        // A terminal inside the Code view.
        assert_eq!(kept(&[VITE, "/bin/zsh", editor]), None);
    }

    #[test]
    fn a_system_program_is_never_stopped() {
        let system = Some(KeptServer::System);
        assert_eq!(kept_of(&[VITE, "-zsh"], false), system);
        assert_eq!(kept(&["/usr/bin/python3 /usr/lib/printer/web.py"]), system);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_process_that_changed_since_is_left_alone() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = LocalDevServer {
            pid: std::process::id(),
            started: "an earlier one".into(),
            kept: None,
        };
        for request in [StopRequest::Graceful, StopRequest::Force] {
            assert!(stop_local_dev_server(&server, port, request).is_err());
        }
    }
}
