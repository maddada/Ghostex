//! The boxes AgentBox makes for `ghostex cloud run --on agentbox`. AgentBox makes, starts and deletes
//! them; everything in between is plain `docker`, here or over SSH on the user's own server.
//!
//! CDXC:AgentBox 2026-12-25 WHY: while AgentBox works it keeps a helper on this computer (its "hub")
//! that listens on every network interface and runs `git push` and `gh` with the user's own sign-ins
//! when a program in a box asks. It has no off switch. A box that runs a project's commands needs none
//! of it, so AgentBox gets a home folder of Ghostex's own (no sign-ins, git settings or skills in it to
//! copy or use, and the user's own AgentBox is left alone), and the helper is stopped after every use.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, MutexGuard, TryLockError};
use std::time::Duration;

use ghostex_gx_cloud::agentbox::{self as rules, Place};
use ghostex_gx_cloud::boat::shell_quote;
use ghostex_gx_cloud::run_box::RunSize;
use serde_json::{json, Value};

use super::cli::{child_path, resolve_agentbox_binary, run, AgentboxOutput};
use super::location::is_valid_ssh_target;
use crate::paths::GxserverPaths;
use crate::platform::process::background_command;

type Answer<T> = Result<T, String>;

const DOCKER_OFF: &str = "Docker isn't running on this computer. Start it (Docker Desktop, OrbStack or the docker service) and try again.";
const QUICK: Duration = Duration::from_secs(60);
/// The first box downloads AgentBox's image, or builds it.
const MAKE: Duration = Duration::from_secs(45 * 60);
const CHANGE: Duration = Duration::from_secs(180);

/// One at a time: the helper is stopped after each use, which would end another's.
static AGENTBOX: Mutex<()> = Mutex::new(());

/// The Docker of one place, with this computer's AgentBox to make boxes in it.
#[derive(Clone, Debug)]
pub(crate) struct Engine {
    /// The user's own home: their Docker and SSH settings.
    home: PathBuf,
    /// The home AgentBox gets.
    own_home: PathBuf,
    place: Place,
    /// Where the server is, `[user@]host[:port]` or a name from the user's SSH settings.
    ssh: Option<String>,
}

/// Which servers the user added to AgentBox, with their SSH addresses.
fn servers(home: &Path) -> Vec<(String, String)> {
    std::fs::read_to_string(home.join(".agentbox/remote-docker-hosts.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|value| value.get("hosts")?.as_object().cloned())
        .into_iter()
        .flatten()
        .filter_map(|(name, host)| {
            let ssh = host.get("ssh")?.as_str()?.to_string();
            (rules::is_server_name(&name) && is_valid_ssh_target(&ssh)).then_some((name, ssh))
        })
        .collect()
}

impl Engine {
    /// What stands in the way before any box is made is said here.
    pub(crate) fn at(paths: &GxserverPaths, place: &Place) -> Answer<Self> {
        if cfg!(windows) {
            return Err("AgentBox runs on macOS and Linux only.".to_string());
        }
        let home = paths.home_dir.clone();
        let ssh = match place {
            Place::Computer => None,
            Place::Server(wanted) => {
                let servers = servers(&home);
                let Some((_, ssh)) = servers.iter().find(|(name, _)| name == wanted) else {
                    let names: Vec<&str> = servers.iter().map(|(name, _)| name.as_str()).collect();
                    return Err(format!(
                        "AgentBox has no server called {wanted}{}. The user adds one in Settings › Cloud Boxes › Advanced: your own server and more clouds.",
                        if names.is_empty() { String::new() } else { format!(" (it has {})", names.join(", ")) }
                    ));
                };
                Some(ssh.clone())
            }
        };
        Ok(Self {
            home,
            own_home: own_home(paths),
            place: place.clone(),
            ssh,
        })
    }

    /// The `agentbox` command, or that it isn't here.
    fn binary(&self) -> Answer<String> {
        resolve_agentbox_binary(&self.home, false).ok_or_else(|| {
            format!(
                "AgentBox isn't installed on this computer. Only the user installs it: Install in Settings › Cloud Boxes (`ghostex settings open --tab cloudBoxes`), which runs `{}`.",
                rules::install_command()
            )
        })
    }

    /// The server's SSH address, as the user gave it to AgentBox.
    pub(crate) fn address(&self) -> Option<&str> {
        self.ssh.as_deref()
    }

    /// Whether there is an `agentbox` command, without starting it: for a caller that can't wait.
    pub(crate) fn is_here(&self) -> bool {
        self.binary().is_ok()
    }

    /// Whether AgentBox itself is here and new enough.
    pub(crate) fn installed(&self) -> Answer<()> {
        let binary = self.binary()?;
        std::fs::create_dir_all(&self.own_home).map_err(unwritten)?;
        let mut command = self.command(Path::new(&binary));
        command.arg("--version");
        let printed = run(command, None, QUICK, "agentbox --version")?;
        if !printed.success {
            return Err(printed.failure_message());
        }
        rules::too_old(&printed.stdout).map_or(Ok(()), Err)
    }

    /// AgentBox with the home of Ghostex's own and nothing from this process's surroundings that
    /// isn't named here: a key in them would reach its helper.
    fn command(&self, binary: &Path) -> Command {
        let mut command = background_command(binary);
        command
            .env_clear()
            .env("HOME", &self.own_home)
            .env("PATH", child_path(binary, &self.home))
            .env("NO_COLOR", "1")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            // Git over SSH would find the user's keys whatever HOME is.
            .env("GIT_SSH_COMMAND", "false")
            .env("DOCKER_CONFIG", self.home.join(".docker"));
        for name in [
            "USER",
            "LOGNAME",
            "LANG",
            "LC_ALL",
            "TMPDIR",
            "XDG_RUNTIME_DIR",
            "DOCKER_HOST",
            "DOCKER_CONTEXT",
            "DOCKER_CONFIG",
            "DOCKER_TLS_VERIFY",
            "DOCKER_CERT_PATH",
        ] {
            if let Some(value) = std::env::var_os(name) {
                command.env(name, value);
            }
        }
        if self.ssh.is_some() {
            if let Some(agent) = std::env::var_os("SSH_AUTH_SOCK") {
                command.env("SSH_AUTH_SOCK", agent);
            }
        }
        // Node may be a version manager's, which looks for its versions under HOME.
        for (name, folder) in [
            ("MISE_DATA_DIR", ".local/share/mise"),
            ("MISE_CONFIG_DIR", ".config/mise"),
            ("MISE_STATE_DIR", ".local/state/mise"),
            ("VOLTA_HOME", ".volta"),
            ("ASDF_DATA_DIR", ".asdf"),
        ] {
            let folder = std::env::var_os(name).map_or_else(|| self.home.join(folder), Into::into);
            if folder.is_dir() {
                command.env(name, folder);
            }
        }
        command.current_dir(&self.own_home);
        command
    }

    /// Runs `agentbox <args…>` and ends its helper.
    fn agentbox(&self, args: &[String], timeout: Duration) -> Answer<AgentboxOutput> {
        let _one = one_at_a_time();
        self.installed()?;
        self.write_settings()?;
        let what = format!("agentbox {}", args.first().map_or("", String::as_str));
        let binary = self.binary()?;
        let mut command = self.command(Path::new(&binary));
        command.args(args);
        let done = run(command, None, timeout, &what);
        self.end_helper(Path::new(&binary));
        let done = done?;
        if done.success {
            return Ok(done);
        }
        let said = plain(&format!("{}\n{}", done.stderr, done.stdout));
        Err(rules::changed(&said).unwrap_or_else(|| reason(&said)))
    }

    fn end_helper(&self, binary: &Path) {
        let mut command = self.command(binary);
        command.args(["hub", "stop"]);
        if let Err(error) = run(command, None, QUICK, "agentbox hub") {
            eprintln!("agentbox: its helper may still run: {error}");
        }
    }

    fn write_settings(&self) -> Answer<()> {
        let dir = self.own_home.join(".agentbox");
        std::fs::create_dir_all(&dir).map_err(unwritten)?;
        // A free one each time: the user's own AgentBox, or anything else, may have the usual one.
        let port = std::net::TcpListener::bind(("0.0.0.0", 0))
            .and_then(|listener| listener.local_addr())
            .map_err(|error| format!("This computer has no free port: {error}"))?
            .port();
        std::fs::write(dir.join("config.yaml"), rules::settings(port)).map_err(unwritten)?;
        if let (Place::Server(name), Some(ssh)) = (&self.place, &self.ssh) {
            let hosts = json!({
                "schema": 1,
                "hosts": { name: { "ssh": ssh, "createdAt": chrono::Utc::now().to_rfc3339() } },
            });
            std::fs::write(dir.join("remote-docker-hosts.json"), hosts.to_string())
                .map_err(unwritten)?;
        }
        Ok(())
    }

    /// `docker <args…>` where the boxes are.
    fn docker(
        &self,
        args: &[&str],
        stdin: Option<&[u8]>,
        timeout: Duration,
    ) -> Answer<AgentboxOutput> {
        let path = crate::agent_hooks::probing::normalize_gxserver_process_path(
            std::env::var("PATH").ok().as_deref(),
            &self.home,
        );
        let what = format!("docker {}", args.first().copied().unwrap_or_default());
        let mut command = match &self.ssh {
            None => {
                let binary = crate::agent_hooks::probing::resolve_cli_command("docker", &self.home)
                    .filter(|path| Path::new(path).is_file())
                    .ok_or("Docker isn't installed on this computer.")?;
                let mut command = background_command(Path::new(&binary));
                command.args(args);
                command
            }
            Some(ssh) => {
                let mut command = background_command(program("ssh", &path));
                command.args(ssh_args(ssh, args));
                command
            }
        };
        command.env("HOME", &self.home).env("PATH", &path);
        run(command, stdin, timeout, &what)
    }

    /// The most a box may use: half of this computer, or all of a server.
    pub(crate) fn size(&self) -> Answer<RunSize> {
        if self.ssh.is_some() {
            return Ok(RunSize {
                vcpus: 0,
                mem_gib: 0,
                usd_per_hour: 0.0,
                disk_gb: 0,
                kind: None,
            });
        }
        let info = self.docker(
            &["info", "--format", "{{.NCPU}} {{.MemTotal}}"],
            None,
            QUICK,
        )?;
        info.success
            .then(|| rules::half_of(&info.stdout))
            .flatten()
            .ok_or_else(|| DOCKER_OFF.to_string())
    }

    /// Whether the first box has to get AgentBox's image.
    pub(crate) fn needs_image(&self) -> bool {
        self.docker(&["image", "ls", "--quiet", rules::IMAGE], None, QUICK)
            .is_ok_and(|images| images.success && images.stdout.trim().is_empty())
    }

    pub(crate) fn make(&self, name: &str, size: &RunSize) -> Answer<()> {
        let folder = self.own_home.join("empty").join(name);
        std::fs::create_dir_all(&folder).map_err(unwritten)?;
        // AgentBox takes the nearest folder above with this file for the project and would copy all of
        // it: with one here it looks no further.
        std::fs::write(folder.join("agentbox.yaml"), "{}\n").map_err(unwritten)?;
        let args = rules::create_args(name, &folder.to_string_lossy(), &self.place, size);
        let made = self.agentbox(&args, MAKE).and_then(|_| {
            // Its git and gh ask the helper, which is gone: with these out of the way the box's own
            // git is used, without any sign-in.
            let unwrapped = self.exec(
                name,
                &[
                    "sudo",
                    "-n",
                    "rm",
                    "-f",
                    "/usr/local/bin/git",
                    "/usr/local/bin/gh",
                ],
                None,
                QUICK,
            )?;
            if !unwrapped.success {
                return Err(unwrapped.failure_message());
            }
            self.close_shared_folders(name)
        });
        if made.is_err() {
            // A half-made box is nobody's.
            let _ = self.delete(name);
        }
        made
    }

    /// Docker's word for how the box is; `None` when there is none.
    pub(crate) fn state(&self, name: &str) -> Answer<Option<String>> {
        let container = rules::container(name);
        let found = self.docker(
            &[
                "container",
                "inspect",
                "--format",
                "{{.State.Status}}",
                &container,
            ],
            None,
            QUICK,
        )?;
        if found.success {
            return Ok(Some(found.stdout.trim().to_string()));
        }
        // Not "no such" alone: a Docker that is off says "no such file or directory" of its socket.
        let said = found.stderr.to_lowercase();
        if said.contains("no such container") || said.contains("no such object") {
            return Ok(None);
        }
        // Docker's own words for it, in its older and newer versions.
        if said.contains("docker daemon") || said.contains("docker api") {
            return Err(match &self.place {
                Place::Computer => DOCKER_OFF.to_string(),
                Place::Server(server) => format!("Docker isn't running on your server {server}."),
            });
        }
        Err(found.failure_message())
    }

    pub(crate) fn start(&self, name: &str) -> Answer<()> {
        self.agentbox(&["start".to_string(), name.to_string()], CHANGE)?;
        self.close_shared_folders(name)
    }

    /// Every AgentBox box has the same editor extensions, the user's own boxes too: a project's
    /// command could leave something there that runs in a box with their sign-ins. Docker mounts them
    /// again at each start.
    fn close_shared_folders(&self, name: &str) -> Answer<()> {
        let mut argv = vec![
            "sudo",
            "-n",
            "sh",
            "-c",
            "for f; do ! mountpoint -q \"$f\" || umount \"$f\" || exit 1; done",
            "sh",
        ];
        argv.extend(rules::SHARED_FOLDERS);
        let closed = self.exec(name, &argv, None, QUICK)?;
        if closed.success {
            Ok(())
        } else {
            Err(format!(
                "The box still shares folders with other AgentBox boxes: {}",
                closed.failure_message()
            ))
        }
    }

    pub(crate) fn stop(&self, name: &str) -> Answer<()> {
        self.agentbox(&["stop".to_string(), name.to_string()], CHANGE)
            .map(|_| ())
    }

    /// Deletes the box and what AgentBox leaves of it.
    pub(crate) fn delete(&self, name: &str) -> Answer<()> {
        let container = rules::container(name);
        if self.state(name)?.is_some() {
            let mounted = self.docker(
                &[
                    "container",
                    "inspect",
                    "--format",
                    "{{json .Mounts}}",
                    &container,
                ],
                None,
                QUICK,
            )?;
            let destroy = ["destroy", name, "-y"].map(str::to_string);
            self.agentbox(&destroy, CHANGE)?;
            if self.state(name)?.is_some() {
                return Err(format!("AgentBox didn't delete the box {name}."));
            }
            let volumes = rules::own_volumes(&mounted.stdout);
            if !volumes.is_empty() {
                let mut args = vec!["volume", "rm", "--force"];
                args.extend(volumes.iter().map(String::as_str));
                self.docker(&args, None, QUICK)?;
            }
        }
        let _ = std::fs::remove_dir_all(self.own_home.join("empty").join(name));
        Ok(())
    }

    /// Runs `argv` in the box as its ordinary user, with no shell on this side of it.
    pub(crate) fn exec(
        &self,
        name: &str,
        argv: &[&str],
        stdin: Option<&[u8]>,
        timeout: Duration,
    ) -> Answer<AgentboxOutput> {
        let container = rules::container(name);
        let mut args = vec!["exec"];
        if stdin.is_some() {
            args.push("--interactive");
        }
        args.extend([
            "--user",
            rules::USER,
            "--workdir",
            rules::USER_HOME,
            &container,
        ]);
        args.extend(argv);
        self.docker(&args, stdin, timeout)
    }
}

/// Short: an SSH socket AgentBox keeps in it has to fit into 104 bytes on a Mac.
fn own_home(paths: &GxserverPaths) -> PathBuf {
    paths.app_state_dir.join("ab")
}

/// Whether AgentBox makes or changes a box now. The first box can take many minutes.
pub(crate) fn busy() -> bool {
    matches!(AGENTBOX.try_lock(), Err(TryLockError::WouldBlock))
}

/// Ends a helper that nobody waits for: gxserver was stopped while AgentBox worked, which goes on
/// without it and may start one later.
pub(crate) fn end_left_helper(paths: &GxserverPaths) {
    let pid_file = own_home(paths).join(".agentbox/hub.pid");
    let Ok(pid) = std::fs::read_to_string(&pid_file) else {
        return;
    };
    let _one = match AGENTBOX.try_lock() {
        Ok(one) => one,
        Err(TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
        Err(TryLockError::WouldBlock) => return,
    };
    // After a restart of the computer the number may be another program's, and AgentBox would end it.
    if !is_helper(pid.trim()) {
        let _ = std::fs::remove_file(&pid_file);
        return;
    }
    let (Ok(engine), Some(binary)) = (
        Engine::at(paths, &Place::Computer),
        resolve_agentbox_binary(&paths.home_dir, false),
    ) else {
        return;
    };
    engine.end_helper(Path::new(&binary));
}

fn is_helper(pid: &str) -> bool {
    pid.parse::<u32>().is_ok()
        && background_command("ps")
            .args(["-o", "command=", "-p", pid])
            .output()
            .is_ok_and(|said| String::from_utf8_lossy(&said.stdout).contains("agentbox"))
}

fn one_at_a_time() -> MutexGuard<'static, ()> {
    AGENTBOX
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn unwritten(error: std::io::Error) -> String {
    format!("Ghostex couldn't write AgentBox's folder: {error}")
}

fn program(name: &str, path: &str) -> OsString {
    std::env::split_paths(path)
        .map(|folder| folder.join(name))
        .find(|file| file.is_file())
        .map_or_else(|| name.into(), Into::into)
}

/// `ssh` to the server, for one `docker` command in its login shell, as AgentBox does it.
fn ssh_args(ssh: &str, docker: &[&str]) -> Vec<String> {
    let (host, port) = match ssh.rsplit_once(':') {
        Some((host, port)) if port.parse::<u16>().is_ok() => (host, Some(port)),
        _ => (ssh, None),
    };
    let mut args: Vec<String> = [
        "-T",
        "-o",
        "BatchMode=yes",
        "-o",
        "LogLevel=ERROR",
        "-o",
        "ConnectTimeout=20",
        "-o",
        "ServerAliveInterval=15",
        "-o",
        "ServerAliveCountMax=4",
    ]
    .map(str::to_string)
    .to_vec();
    if let Some(port) = port {
        args.extend(["-p".to_string(), port.to_string()]);
    }
    let words: Vec<String> = std::iter::once("docker")
        .chain(docker.iter().copied())
        .map(shell_quote)
        .collect();
    args.extend([
        "--".to_string(),
        host.to_string(),
        format!("bash -lc {}", shell_quote(&words.join(" "))),
    ]);
    args
}

/// What a terminal program printed, without its colours and spinners.
fn plain(text: &str) -> String {
    let mut lines = String::new();
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\u{1b}' => {
                if chars.next_if_eq(&'[').is_some() {
                    while chars.next().is_some_and(|ch| !ch.is_ascii_alphabetic()) {}
                }
                lines.push('\n');
            }
            '\r' => lines.push('\n'),
            '\n' => lines.push('\n'),
            ch if ch.is_control() => {}
            ch => lines.push(ch),
        }
    }
    lines
}

/// The last lines of a failure, without the spinner's and the frame around them.
fn reason(said: &str) -> String {
    let lines: Vec<&str> = said
        .lines()
        .map(|line| line.trim_matches(|ch: char| ch.is_whitespace() || "│■●◇┌└".contains(ch)))
        .filter(|line| !line.is_empty() && !line.starts_with(['◒', '◐', '◓', '◑']))
        .collect();
    // The whole `docker run` line isn't what went wrong.
    let line = |line: &&str| line.chars().take(300).collect::<String>();
    let last = &lines[lines.len().saturating_sub(4)..];
    match last {
        [] => "AgentBox failed without saying why.".to_string(),
        last => last.iter().map(line).collect::<Vec<_>>().join("\n"),
    }
}
