//! Signing a workspace in to `gh` or `gws`: Ghostex runs the tool's own login against the
//! workspace's config folder, reads the link it prints (and `gh`'s one-time code), and leaves it
//! waiting in the background for the browser to finish; Settings and the CLI open the link.
//!
//! CDXC:Connectors 2026-10-16 WHY:
//! Both logins print their link and wait when they have no terminal (`gh auth login --web` prints a device code and github.com/login/device; `gws auth login` prints Google's page and waits for its redirect to a local port), and neither opens a browser then (checked on gh 2.97.0 and gws 0.22.5), so Ghostex opens it once. `gws` needs the user's own Google Cloud OAuth client, which is copied from their usual `gws` folder. `gh` keeps the workspace's token in the workspace's folder (`--insecure-storage`, as the user's own `gh` does here) rather than the system keychain, which `gh` shares between folders signed in as the same account: a workspace's sign-out would have signed their usual `gh` out too. Signing out is deleting the folder, for the same reason.

use std::collections::HashMap;
use std::fs;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use crate::paths::GxserverPaths;

use super::tools::{config_dir, executable, tool_env, CliTool};

/// How long Ghostex waits for the login to print its link.
const LINK_WITHIN: Duration = Duration::from_secs(20);
/// A login nobody finishes is stopped after this.
const LOGIN_WITHIN: Duration = Duration::from_secs(15 * 60);

/// Logins waiting for the browser, by config folder.
static ACTIVE: Mutex<Option<HashMap<PathBuf, Child>>> = Mutex::new(None);

fn with_active<T>(f: impl FnOnce(&mut HashMap<PathBuf, Child>) -> T) -> T {
    let mut guard = ACTIVE.lock().unwrap_or_else(PoisonError::into_inner);
    f(guard.get_or_insert_with(HashMap::new))
}

type ChangeListener = Arc<dyn Fn(&str) + Send + Sync>;
static CHANGE_LISTENER: Mutex<Option<ChangeListener>> = Mutex::new(None);

/// Called with the workspace id when one of its logins finishes or stops.
pub(crate) fn set_changed_listener(listener: ChangeListener) {
    *CHANGE_LISTENER
        .lock()
        .unwrap_or_else(PoisonError::into_inner) = Some(listener);
}

fn notify_changed(workspace: &str) {
    let listener = CHANGE_LISTENER
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    if let Some(listener) = listener {
        listener(workspace);
    }
}

/// Whether a login for the tool is waiting for the browser.
pub(crate) fn signing_in(paths: &GxserverPaths, workspace: &str, tool: CliTool) -> bool {
    let dir = config_dir(paths, workspace, tool);
    with_active(|active| match active.get_mut(&dir) {
        Some(child) => matches!(child.try_wait(), Ok(None)),
        None => false,
    })
}

/// Whether a login is waiting under `key` for the browser.
pub(crate) fn login_waiting(key: &Path) -> bool {
    with_active(|active| match active.get_mut(key) {
        Some(child) => matches!(child.try_wait(), Ok(None)),
        None => false,
    })
}

/// Stops a login and what it started: `gws` is a Node wrapper that runs the real `gws` as its
/// child, so the whole process group goes.
fn stop_child(child: &mut Child) {
    #[cfg(unix)]
    // SAFETY: signals the login's own process group, which `sign_in` created for it.
    unsafe {
        libc::kill(-(child.id() as i32), libc::SIGKILL);
    }
    let _ = child.kill();
    let _ = child.wait();
}

/// Stops the login waiting under `key`, if any.
pub(crate) fn stop_login(dir: &Path) {
    if let Some(mut child) = with_active(|active| active.remove(dir)) {
        stop_child(&mut child);
    }
}

fn create_private_dir(dir: &Path) -> Result<(), String> {
    fs::create_dir_all(dir)
        .map_err(|error| format!("Couldn't make the sign-in folder: {error}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
    }
    // Windows: the folder's inherited access would let every local account read the sign-in.
    crate::platform::owner_only::restrict_dir(dir);
    Ok(())
}

/// What a started login shows the user.
pub(crate) struct CliSignIn {
    pub(crate) url: String,
    /// `gh`'s one-time code, typed on github.com/login/device.
    pub(crate) code: Option<String>,
}

/// Reads what a login prints, line by line, until `parse` has its link (and code, when `parse`
/// needs one): `parse` is given each line with the link and code found so far, and answers
/// whether it has everything.
pub(crate) fn read_link(
    lines: &mpsc::Receiver<String>,
    parse: impl Fn(&str, &mut Option<String>, &mut Option<String>) -> bool,
) -> Option<CliSignIn> {
    let deadline = std::time::Instant::now() + LINK_WITHIN;
    let mut url = None;
    let mut code = None;
    while let Some(left) = deadline.checked_duration_since(std::time::Instant::now()) {
        let Ok(line) = lines.recv_timeout(left) else {
            break;
        };
        if parse(line.trim(), &mut url, &mut code) {
            return url.map(|url| CliSignIn { url, code });
        }
    }
    None
}

/// The first `https://` address in a line.
pub(crate) fn https_link(line: &str) -> Option<String> {
    let start = line.find("https://")?;
    Some(
        line[start..]
            .split_whitespace()
            .next()
            .unwrap_or_default()
            .to_string(),
    )
}

/// `gh`'s link and one-time code, or `gws`'s link.
fn tool_link(
    tool: CliTool,
    line: &str,
    url: &mut Option<String>,
    code: &mut Option<String>,
) -> bool {
    if let Some(rest) = line.split("one-time code:").nth(1) {
        *code = Some(rest.trim().to_string());
    }
    if let Some(link) = https_link(line) {
        *url = Some(link);
    }
    match tool {
        CliTool::Gh => url.is_some() && code.is_some(),
        CliTool::Gws => url.is_some(),
    }
}

/// What the row says when the login printed no link (and code) in time: `gh` asks GitHub for its
/// code, so a connection problem is the likely cause.
fn no_link_message(tool: CliTool) -> String {
    match tool {
        CliTool::Gh => {
            "GitHub didn't send a sign-in code. Check your connection, then try again.".to_string()
        }
        CliTool::Gws => format!(
            "{} didn't show a sign-in link. Check your connection, then try again.",
            tool.name()
        ),
    }
}

/// Stops the workspace's login for the tool, waiting for its link or for the browser.
pub(crate) fn cancel_sign_in(paths: &GxserverPaths, workspace: &str, tool: CliTool) {
    stop_login(&config_dir(paths, workspace, tool));
    notify_changed(workspace);
}

/// Starts the tool's login for the workspace and returns the link to open (and `gh`'s code). A
/// login already waiting is replaced, so the newest link is the one that works.
pub(crate) fn sign_in(
    paths: &GxserverPaths,
    workspace: &str,
    tool: CliTool,
) -> Result<CliSignIn, String> {
    let program = executable(tool).ok_or_else(|| {
        format!(
            "{} isn't installed on this computer. Install it first, then sign in again.",
            tool.name()
        )
    })?;
    let dir = config_dir(paths, workspace, tool);
    create_private_dir(&dir)?;
    if tool == CliTool::Gws {
        super::client::ensure_client(paths, &dir)?;
    }
    let mut command = crate::platform::process::background_command(&program);
    match tool {
        CliTool::Gh => command.args([
            "auth",
            "login",
            "--hostname",
            "github.com",
            "--git-protocol",
            "https",
            "--web",
            "--insecure-storage",
        ]),
        CliTool::Gws => command.args(["auth", "login"]),
    };
    for (name, value) in tool_env(paths, workspace, tool) {
        command.env(name, value);
    }
    let workspace = workspace.to_string();
    run_login(
        tool.name(),
        &no_link_message(tool),
        command,
        dir,
        move |lines| read_link(lines, |line, url, code| tool_link(tool, line, url, code)),
        move |_| notify_changed(&workspace),
    )
}

/// The key the computer's own `gh` login waits under (it has no workspace folder).
fn machine_gh_key() -> PathBuf {
    PathBuf::from("<computer gh login>")
}

/// How the computer's own `gh` login went: `None` while none was started.
static MACHINE_GH_RESULT: Mutex<Option<MachineGhLogin>> = Mutex::new(None);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MachineGhLogin {
    Waiting,
    Done,
    Failed,
}

fn set_machine_gh_result(result: MachineGhLogin) {
    *MACHINE_GH_RESULT
        .lock()
        .unwrap_or_else(PoisonError::into_inner) = Some(result);
}

/// CDXC:AddProject 2026-11-25 DECISION:
/// User, of signing in from Add Project's GitHub repository list: "we must use gh cli please".
/// The computer's own `gh auth login --web` runs here (no workspace folder, gh's usual storage, as
/// when the user signs in from a terminal on that computer), and only the one-time code and
/// GitHub's device page leave gxserver. Ghostex stores no token; the remote computer's own `gh`
/// holds the sign-in, which is the one its clones use.
/// SEE-ALSO: server/src/github_repositories.rs (the `/api/githubSignIn` request).
pub(crate) fn sign_in_machine_gh(
    on_done: impl FnOnce(bool) + Send + 'static,
) -> Result<CliSignIn, String> {
    let program = executable(CliTool::Gh).ok_or_else(|| {
        "GitHub CLI (gh) isn't installed on this computer. Install it first, then sign in again."
            .to_string()
    })?;
    let mut command = crate::platform::process::background_command(&program);
    command.args([
        "auth",
        "login",
        "--hostname",
        "github.com",
        "--git-protocol",
        "https",
        "--web",
    ]);
    command.env("GH_NO_UPDATE_NOTIFIER", "1");
    let started = run_login(
        CliTool::Gh.name(),
        &no_link_message(CliTool::Gh),
        command,
        machine_gh_key(),
        |lines| {
            read_link(lines, |line, url, code| {
                tool_link(CliTool::Gh, line, url, code)
            })
        },
        move |ended| {
            // A login replaced by a newer one leaves the newer one's state alone.
            let Some(success) = ended else {
                return;
            };
            set_machine_gh_result(if success {
                MachineGhLogin::Done
            } else {
                MachineGhLogin::Failed
            });
            on_done(success);
        },
    )?;
    set_machine_gh_result(MachineGhLogin::Waiting);
    Ok(started)
}

/// Where the computer's own `gh` login stands.
pub(crate) fn machine_gh_login() -> Option<MachineGhLogin> {
    *MACHINE_GH_RESULT
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

/// Stops the computer's own `gh` login, if one is waiting.
pub(crate) fn cancel_machine_gh_login() {
    stop_login(&machine_gh_key());
    let mut result = MACHINE_GH_RESULT
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    if *result == Some(MachineGhLogin::Waiting) {
        *result = None;
    }
}

/// Runs a login that prints its link and waits for the browser: reads the link (and code) with
/// `read`, leaves the login waiting under `key` and calls `finished` with whether it succeeded once
/// it ends or is stopped (`None` when a newer login under `key` replaced it). A login already
/// waiting under `key` is replaced, and the login can be stopped under `key` while its link is read.
/// `name` is the tool's name in messages; `no_link` is the error when no link comes in time.
pub(crate) fn run_login(
    name: &str,
    no_link: &str,
    mut command: std::process::Command,
    key: PathBuf,
    read: impl FnOnce(&mpsc::Receiver<String>) -> Option<CliSignIn>,
    finished: impl FnOnce(Option<bool>) + Send + 'static,
) -> Result<CliSignIn, String> {
    stop_login(&key);
    command
        .env("PATH", crate::platform::live_path::value())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    let mut child = command
        .spawn()
        .map_err(|error| format!("Couldn't start {name}: {error}"))?;
    let (sender, lines) = mpsc::channel::<String>();
    let readers: Vec<Box<dyn Read + Send>> = [
        child
            .stdout
            .take()
            .map(|out| Box::new(out) as Box<dyn Read + Send>),
        child
            .stderr
            .take()
            .map(|err| Box::new(err) as Box<dyn Read + Send>),
    ]
    .into_iter()
    .flatten()
    .collect();
    for reader in readers {
        let sender = sender.clone();
        // Read to the end, so the login never blocks on a full pipe while it waits.
        std::thread::spawn(move || {
            for line in BufReader::new(reader).lines().map_while(Result::ok) {
                let _ = sender.send(line);
            }
        });
    }
    drop(sender);
    // Waiting under `key` already, so Cancel (`stop_login`) ends it while the link is read.
    let pid = child.id();
    with_active(|active| active.insert(key.clone(), child));
    let started = read(&lines);
    if !with_active(|active| active.get(&key).is_some_and(|child| child.id() == pid)) {
        // Cancelled, or replaced by a newer login, while the link was read.
        return Err("The sign-in was cancelled.".to_string());
    }
    let Some(started) = started else {
        stop_login(&key);
        return Err(no_link.to_string());
    };
    std::thread::spawn(move || {
        let deadline = std::time::Instant::now() + LOGIN_WITHIN;
        loop {
            std::thread::sleep(Duration::from_secs(1));
            // `None` once the login ended (or another one replaced it); `Some(true)` when it
            // ended signed in.
            let ended = with_active(|active| match active.get_mut(&key) {
                Some(child) if child.id() == pid => match child.try_wait() {
                    Ok(None) => None,
                    Ok(Some(status)) => Some(status.success()),
                    Err(_) => Some(false),
                },
                _ => Some(false),
            });
            let timed_out = std::time::Instant::now() >= deadline;
            if ended.is_some() || timed_out {
                let replaced =
                    with_active(|active| active.get(&key).is_some_and(|child| child.id() != pid));
                if replaced {
                    finished(None);
                } else {
                    stop_login(&key);
                    finished(Some(ended.unwrap_or(false)));
                }
                return;
            }
        }
    });
    Ok(started)
}

/// Signs the workspace out of the tool: its folder goes away (a `gws` client the workspace chose
/// stays), so its agents use the user's usual sign-in again.
pub(crate) fn sign_out(paths: &GxserverPaths, workspace: &str, tool: CliTool) {
    let dir = config_dir(paths, workspace, tool);
    stop_login(&dir);
    let kept = super::client::kept_client(&dir);
    let _ = fs::remove_dir_all(&dir);
    if let Some(client) = kept {
        super::client::restore_client(&dir, &client);
    }
    notify_changed(workspace);
}
