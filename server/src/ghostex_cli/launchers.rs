use std::path::{Component, Path, PathBuf};
use std::process::Command;
#[cfg(any(target_os = "linux", test))]
use std::process::Stdio;

use serde_json::{json, Value};

use crate::ghostex_cli::args::Flags;
use crate::ghostex_cli::rpc::{call_gxserver_rpc, CliError, CliResult};

/*
CDXC:Cli 2026-07-13:
Faithful port of the Node CLI's tool launchers: interactive shell resolution,
desktop activation, ghostex-history/bd/gxserver
binary discovery, and the shared interactive process runner. Resolution order and error strings must
match scripts/ghostex-cli.mjs so installed bundles, remote Ubuntu packages,
and source checkouts keep resolving the exact same binaries.
*/

const CLI_POSIX_SHELL_NAMES: [&str; 7] = ["ash", "bash", "dash", "ksh", "mksh", "sh", "zsh"];
const CLI_LOGIN_COMMAND_SHELL_NAMES: [&str; 2] = ["bash", "zsh"];

/// A resolved external tool launch plan (command, prefix args, optional cwd,
/// and environment overrides layered over the inherited environment).
#[derive(Clone, Debug)]
pub struct Launch {
    pub command: String,
    pub args: Vec<String>,
    pub cwd: Option<PathBuf>,
    pub env: Vec<(String, String)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ShellLaunch {
    pub command_flag: String,
    pub executable: String,
    pub login_flag: String,
}

/// JS shellQuote: always single-quote, escaping embedded single quotes.
pub fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

/// JS shellWord: bare word when safe, otherwise shellQuote.
pub fn shell_word(value: &str) -> String {
    let is_safe = !value.is_empty()
        && value.chars().all(|c| {
            c.is_ascii_alphanumeric()
                || matches!(c, '_' | '@' | '%' | '+' | '=' | ':' | ',' | '.' | '/' | '-')
        });
    if is_safe {
        value.to_string()
    } else {
        shell_quote(value)
    }
}

pub fn resolve_cli_interactive_shell_launch() -> ShellLaunch {
    resolve_cli_interactive_shell_launch_impl(
        cfg!(target_os = "macos"),
        std::env::var("SHELL").ok().as_deref(),
        &|candidate| is_executable_file_sync(Path::new(candidate)),
    )
}

fn resolve_cli_interactive_shell_launch_impl(
    is_darwin: bool,
    shell_env: Option<&str>,
    is_executable: &dyn Fn(&str) -> bool,
) -> ShellLaunch {
    /*
    Remote `ghostex attach` runs from the bundled CLI on the target machine, so
    it must not spawn macOS-only /bin/zsh on Ubuntu. Keep macOS pinned to zsh
    for compatibility, but resolve Linux attaches through an installed POSIX
    shell so SSH attaches reach zmx instead of failing with ENOENT.
    */
    if is_darwin {
        return ShellLaunch {
            command_flag: "-lc".to_string(),
            executable: "/bin/zsh".to_string(),
            login_flag: "-l".to_string(),
        };
    }
    let candidates = cli_interactive_shell_candidates(shell_env);
    let executable = candidates
        .iter()
        .find(|candidate| is_executable(candidate))
        .cloned()
        .or_else(|| candidates.first().cloned())
        .unwrap_or_else(|| "/bin/sh".to_string());
    ShellLaunch {
        command_flag: cli_shell_command_flag(&executable),
        login_flag: cli_shell_login_flag(&executable),
        executable,
    }
}

fn cli_interactive_shell_candidates(shell_env: Option<&str>) -> Vec<String> {
    let mut candidates: Vec<String> = Vec::new();
    let shell = shell_env.unwrap_or("").trim().to_string();
    if !shell.is_empty() && is_supported_cli_posix_shell(&shell) {
        candidates.push(shell);
    }
    candidates.extend(
        ["/bin/bash", "/usr/bin/bash", "/bin/sh", "/usr/bin/sh"]
            .into_iter()
            .map(str::to_string),
    );
    unique_strings(&candidates)
}

pub fn unique_strings(values: &[String]) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    let mut unique = Vec::new();
    for value in values {
        let normalized = value.trim().to_string();
        if !normalized.is_empty() && seen.insert(normalized.clone()) {
            unique.push(normalized);
        }
    }
    unique
}

fn shell_basename_lowercase(shell_path: &str) -> String {
    Path::new(shell_path)
        .file_name()
        .map(|name| name.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

fn is_supported_cli_posix_shell(shell_path: &str) -> bool {
    CLI_POSIX_SHELL_NAMES.contains(&shell_basename_lowercase(shell_path).as_str())
}

fn cli_shell_command_flag(shell_path: &str) -> String {
    if CLI_LOGIN_COMMAND_SHELL_NAMES.contains(&shell_basename_lowercase(shell_path).as_str()) {
        "-lc".to_string()
    } else {
        "-c".to_string()
    }
}

fn cli_shell_login_flag(shell_path: &str) -> String {
    if CLI_LOGIN_COMMAND_SHELL_NAMES.contains(&shell_basename_lowercase(shell_path).as_str()) {
        "-l".to_string()
    } else {
        String::new()
    }
}

/// JS cliShellCommandString: `<shell> <flag> '<command>'` for embedding in a
/// remote/provider attach command line.
pub fn cli_shell_command_string(command: &str) -> String {
    let shell = resolve_cli_interactive_shell_launch();
    format!(
        "{} {} {}",
        shell_word(&shell.executable),
        shell.command_flag,
        shell_quote(command)
    )
}

/// JS sleep(ms).
pub fn sleep(ms: u64) {
    std::thread::sleep(std::time::Duration::from_millis(ms));
}

// ---------------------------------------------------------------------------
// Path helpers (fileExistsSync / isExecutableFileSync / uniquePaths / roots)
// ---------------------------------------------------------------------------

/// JS fileExistsSync: realpathSync succeeds (existing file or directory,
/// following symlinks; broken symlinks are treated as missing).
pub fn file_exists_sync(path: &Path) -> bool {
    std::fs::canonicalize(path).is_ok()
}

/// JS isExecutableFileSync: accessSync(path, X_OK).
pub fn is_executable_file_sync(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let Ok(c_path) = std::ffi::CString::new(path.as_os_str().as_bytes()) else {
            return false;
        };
        unsafe { libc::access(c_path.as_ptr(), libc::X_OK) == 0 }
    }
    #[cfg(not(unix))]
    {
        path.exists()
    }
}

/// JS path.resolve: absolute against cwd plus lexical `.`/`..` normalization.
pub fn js_path_resolve(path: &Path) -> PathBuf {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("/"))
            .join(path)
    };
    let mut resolved = PathBuf::new();
    for component in absolute.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                resolved.pop();
            }
            other => resolved.push(other.as_os_str()),
        }
    }
    resolved
}

/// JS uniquePaths: skip falsy entries, normalize with path.resolve, dedupe.
pub fn unique_paths(paths: &[Option<PathBuf>]) -> Vec<PathBuf> {
    let mut seen = std::collections::HashSet::new();
    let mut unique = Vec::new();
    for candidate in paths.iter().flatten() {
        if candidate.as_os_str().is_empty() {
            continue;
        }
        let normalized = js_path_resolve(candidate);
        if seen.insert(normalized.clone()) {
            unique.push(normalized);
        }
    }
    unique
}

/// The installed CLI executable (realpath, mirroring Node module URL
/// resolution through the /usr/local/bin symlink into the app bundle).
pub fn current_cli_executable() -> PathBuf {
    std::env::current_exe()
        .map(|exe| std::fs::canonicalize(&exe).unwrap_or(exe))
        .map(|exe| merged_cli_entry(&exe).unwrap_or(exe))
        .unwrap_or_else(|_| PathBuf::from("ghostex"))
}

/// The file this program runs from, for [`cli_command`]. Linux adds ` (deleted)` once an update
/// replaced it; the name in front is where the new one is.
pub fn running_program() -> std::io::Result<PathBuf> {
    let program = std::env::current_exe()?;
    if cfg!(target_os = "linux") {
        if let Some(path) = program
            .to_str()
            .and_then(|path| path.strip_suffix(" (deleted)"))
        {
            return Ok(PathBuf::from(path));
        }
    }
    Ok(program)
}

/// Starts `program`, this very program ([`running_program`]), as the `ghostex` CLI.
///
/// CDXC:Cli 2026-12-20 WHY:
/// gxserver and the CLI are one program that goes by the name it is started with (`invoked_as_cli` in server/src/main.rs), and on Linux `current_exe` names gxserver even in a process started as `ghostex`. Running that path as it is starts gxserver, which answered every Ghostex tool in 13.8.0's Codex chats with "Unknown gxserver command". On Windows the file's own name decides, so `program` must be `ghostex.exe` there, which it is in a process started as the CLI.
pub fn cli_command(program: &Path) -> Command {
    #[allow(unused_mut)]
    let mut command = Command::new(program);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.arg0("ghostex");
    }
    command
}

/// CDXC:Cli 2026-10-23 WHY:
/// On macOS and Linux `ghostex` is a link to gxserver (CDXC:Release 2026-10-23 in server/src/main.rs), so the realpath above names gxserver, and Linux reports that path as the executable even before it. Callers need the CLI's own entry: its folder holds `skills/` in the app bundle, and the path is what sessions run as `GHOSTEX_CLI_EXECUTABLE`, where gxserver's own name would start the server instead. The bundle's entry is `Contents/Resources/CLI/ghostex`; every other layout keeps the `ghostex` link beside gxserver. Windows reports a hard link under its own name, so `ghostex.exe` needs no mapping.
pub(crate) fn merged_cli_entry(executable: &Path) -> Option<PathBuf> {
    if executable.file_name()? != "gxserver" {
        return None;
    }
    let bin_dir = &package_bin_dir(executable)?;
    if cfg!(target_os = "macos") {
        // <app>/Contents/Resources/Web/gxserver/bin/gxserver
        let resources = bin_dir.parent()?.parent()?.parent()?;
        let bundle_cli = resources.join("CLI").join("ghostex");
        if resources.file_name()? == "Resources" && bundle_cli.exists() {
            return Some(bundle_cli);
        }
    }
    let sibling = bin_dir.join("ghostex");
    sibling.exists().then_some(sibling)
}

/// The package `bin` folder of a program's realpath: its own folder, or for a program inside one
/// of the package's app bundles (`<package>/GhostexServer.app/Contents/MacOS/gxserver`), the
/// `<package>/bin` folder whose links lead there and which holds the `ghostex` link beside it.
///
/// CDXC:RemotePairing 2026-11-04 WHY: on macOS gxserver and zmx run from app bundles so macOS keeps their privacy grants across builds (package-macos-gxserver-bundles.sh), and every lookup of a program "beside gxserver" by gxserver's realpath would otherwise search the bundle's Contents/MacOS.
pub fn package_bin_dir(executable: &Path) -> Option<PathBuf> {
    let folder = executable.parent()?;
    let bundle = Some(folder)
        .filter(|folder| folder.file_name() == Some("MacOS".as_ref()))
        .and_then(Path::parent)
        .filter(|contents| contents.file_name() == Some("Contents".as_ref()))
        .and_then(Path::parent)
        .filter(|bundle| bundle.extension() == Some("app".as_ref()));
    match bundle {
        Some(bundle) => Some(bundle.parent()?.join("bin")),
        // A Native chat's own small program sits one folder below (acp/small_program.rs).
        None => crate::acp::small_program::out_of_folder(executable)
            .or_else(|| Some(folder.to_path_buf())),
    }
}

/// Directory holding this CLI (Node: path.dirname(fileURLToPath(import.meta.url))).
pub fn cli_dir() -> PathBuf {
    current_cli_executable()
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."))
}

fn env_path(name: &str) -> Option<PathBuf> {
    let value = std::env::var(name).ok()?;
    if value.is_empty() {
        return None;
    }
    Some(PathBuf::from(value))
}

pub fn ghostex_bundled_web_resource_roots(cli_dir: &Path) -> Vec<PathBuf> {
    /*
    Installed app CLIs moved from Web/cli to CLI, but zmx/gxserver
    runtime assets still live under Web. Check both the new sibling Web folder
    and the legacy parent layout so old dev bundles and new release bundles
    resolve app-owned tools without PATH fallbacks.
    */
    unique_paths(&[
        Some(cli_dir.join("..").join("Web")),
        Some(cli_dir.join("..")),
    ])
}

pub fn find_ghostex_source_root(start_path: Option<&Path>) -> Option<PathBuf> {
    let mut current = js_path_resolve(
        start_path
            .map(Path::to_path_buf)
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_else(|| PathBuf::from("."))
            .as_path(),
    );
    loop {
        if file_exists_sync(&current.join("scripts").join("ghostex-cli.mjs")) {
            return Some(current);
        }
        let parent = current.parent().map(Path::to_path_buf)?;
        if parent == current {
            return None;
        }
        current = parent;
    }
}

fn default_launch_roots(cli_dir: &Path) -> Vec<PathBuf> {
    let mut candidates: Vec<Option<PathBuf>> = ghostex_bundled_web_resource_roots(cli_dir)
        .into_iter()
        .map(Some)
        .collect();
    candidates.push(Some(js_path_resolve(&cli_dir.join(".."))));
    candidates.push(env_path("GHOSTEX_SOURCE_ROOT"));
    candidates.push(find_ghostex_source_root(None));
    unique_paths(&candidates)
}

// ---------------------------------------------------------------------------
// Interactive process runner
// ---------------------------------------------------------------------------

fn spawn_error(command: &str, error: &std::io::Error) -> CliError {
    // Node's spawn rejects with `spawn <command> ENOENT` style messages.
    let detail = match error.kind() {
        std::io::ErrorKind::NotFound => "ENOENT".to_string(),
        std::io::ErrorKind::PermissionDenied => "EACCES".to_string(),
        _ => error.to_string(),
    };
    CliError::Other(format!("spawn {command} {detail}"))
}

/// Spawn an interactive child sharing the terminal (stdio inherit), wait for
/// exit, return the exit code. Mirrors runInteractiveProcess in the Node CLI.
pub fn run_interactive_process(
    command: &str,
    args: &[String],
    cwd: Option<&std::path::Path>,
    env: &[(String, String)],
) -> CliResult<i32> {
    let mut child = Command::new(command);
    #[cfg(windows)]
    {
        use std::io::IsTerminal;
        if !std::io::stdin().is_terminal() && !std::io::stdout().is_terminal() {
            crate::platform::process::NoConsoleWindow::no_console_window(&mut child);
        }
    }
    child.args(args);
    if let Some(cwd) = cwd {
        child.current_dir(cwd);
    }
    for (key, value) in env {
        child.env(key, value);
    }
    let status = child
        .status()
        .map_err(|error| spawn_error(command, &error))?;
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        if let Some(signal) = status.signal() {
            // Node re-raises the child's terminating signal on itself.
            unsafe {
                libc::signal(signal, libc::SIG_DFL);
                libc::kill(std::process::id() as libc::pid_t, signal);
            }
            let code = 128 + signal;
            crate::ghostex_cli::set_exit_code(code);
            return Ok(code);
        }
    }
    let code = status.code().unwrap_or(0);
    crate::ghostex_cli::set_exit_code(code);
    Ok(code)
}

/// Run a command string through the user's interactive shell, mirrors
/// runInteractiveShellCommand (resolveCliInteractiveShellLaunch semantics).
pub fn run_interactive_shell_command(
    command: &str,
    cwd: Option<&std::path::Path>,
) -> CliResult<i32> {
    #[cfg(windows)]
    {
        let shell = crate::platform::shell::command_shell();
        return run_interactive_process(
            &shell.executable,
            &shell.interactive_script_args(command),
            cwd,
            &[],
        );
    }
    #[cfg(not(windows))]
    let shell = resolve_cli_interactive_shell_launch();
    #[cfg(not(windows))]
    run_interactive_process(
        &shell.executable,
        &[shell.command_flag.clone(), command.to_string()],
        cwd,
        &[],
    )
}

// ---------------------------------------------------------------------------
// Desktop launch (`gx`)
// ---------------------------------------------------------------------------

#[cfg(any(target_os = "macos", test))]
const GHOSTEX_GPUI_BUNDLE_ID: &str = "com.madda.ghostex.gpui";
#[cfg(any(target_os = "windows", target_os = "linux", test))]
const WINDOWS_GHOSTEX_DESKTOP_SCRIPT: &str = r#"
$ErrorActionPreference = 'Stop'
# A portable copy (a `.portable` file beside its current folder) is a separate app, not this one.
function Get-GhostexDesktop {
    Get-Process -Name 'Ghostex','ghostex-gpui-runtime' -ErrorAction SilentlyContinue |
        Where-Object { -not ($_.Path -and (Test-Path -LiteralPath (Join-Path (Split-Path -Parent (Split-Path -Parent $_.Path)) '.portable') -PathType Leaf)) }
}
$running = @(Get-GhostexDesktop)
if ($running.Count -gt 0) {
    $process = $null
    for ($attempt = 0; $attempt -lt 20 -and -not $process; $attempt++) {
        $process = Get-GhostexDesktop |
            Where-Object { $_.MainWindowHandle -ne 0 } |
            Select-Object -First 1
        if ($process) { break }
        Start-Sleep -Milliseconds 100
    }
    if (-not $process) {
        throw 'Ghostex is running but its desktop window is not available yet.'
    }
    Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class GhostexWindowActivation {
    [DllImport("user32.dll")]
    public static extern bool ShowWindowAsync(IntPtr hWnd, int nCmdShow);
    [DllImport("user32.dll")]
    public static extern bool SetForegroundWindow(IntPtr hWnd);
}
'@
    [void][GhostexWindowActivation]::ShowWindowAsync($process.MainWindowHandle, 9)
    [void][GhostexWindowActivation]::SetForegroundWindow($process.MainWindowHandle)
    $shell = New-Object -ComObject WScript.Shell
    [void]$shell.AppActivate($process.Id)
    exit 0
}
$programFiles = $env:ProgramW6432
if (-not $programFiles) {
    $programFiles = [Environment]::GetFolderPath([Environment+SpecialFolder]::ProgramFiles)
}
$candidates = @()
$data = Join-Path $env:LOCALAPPDATA 'Ghostex/Data'
if ($env:GHOSTEX_HOME -and [IO.Path]::IsPathRooted($env:GHOSTEX_HOME)) { $data = $env:GHOSTEX_HOME }
$appDirFile = Join-Path $data 'gxserver/windows-app-dir'
if (Test-Path -LiteralPath $appDirFile -PathType Leaf) {
    $appDir = (Get-Content -LiteralPath $appDirFile -Raw).Trim()
    if ($appDir) { $candidates += Join-Path $appDir 'Ghostex.exe' }
}
$candidates += Join-Path $env:LOCALAPPDATA 'Ghostex/current/Ghostex.exe'
$candidates += Join-Path (Join-Path $programFiles 'Ghostex') 'Ghostex.exe'
$executable = $candidates | Where-Object { Test-Path -LiteralPath $_ -PathType Leaf } | Select-Object -First 1
if (-not $executable) {
    throw "Ghostex desktop app is not installed at $($candidates -join ' or ')."
}
Start-Process -FilePath $executable -WorkingDirectory (Split-Path -Parent $executable)
"#;

#[cfg(any(target_os = "macos", test))]
fn enclosing_macos_app_bundle(executable: &Path) -> Option<PathBuf> {
    executable
        .ancestors()
        .find(|ancestor| {
            ancestor
                .extension()
                .is_some_and(|extension| extension.to_string_lossy().eq_ignore_ascii_case("app"))
        })
        .map(Path::to_path_buf)
}

#[cfg(any(target_os = "macos", test))]
fn resolve_macos_desktop_launch(executable: &Path) -> Launch {
    let args = enclosing_macos_app_bundle(executable)
        .map(|bundle| vec![bundle.to_string_lossy().to_string()])
        .unwrap_or_else(|| vec!["-b".to_string(), GHOSTEX_GPUI_BUNDLE_ID.to_string()]);
    Launch {
        command: "/usr/bin/open".to_string(),
        args,
        cwd: None,
        env: Vec::new(),
    }
}

#[cfg(any(target_os = "windows", target_os = "linux", test))]
fn resolve_windows_desktop_launch() -> Launch {
    Launch {
        command: "powershell.exe".to_string(),
        args: vec![
            "-NoProfile".to_string(),
            "-NonInteractive".to_string(),
            "-Command".to_string(),
            WINDOWS_GHOSTEX_DESKTOP_SCRIPT.to_string(),
        ],
        cwd: None,
        env: Vec::new(),
    }
}

/// A portable copy's CLI opens that copy's app, never the installed one; when the copy already
/// runs, the app's single-instance lock brings its window forward (apps/desktop/src/windows_single_instance.rs).
#[cfg(target_os = "windows")]
fn resolve_windows_portable_desktop_launch(copy: &ghostex_paths::portable::PortableCopy) -> Launch {
    let executable = copy.app_executable();
    let quote =
        |path: &Path| crate::platform::shell::powershell_single_quote(&path.to_string_lossy());
    Launch {
        command: "powershell.exe".to_string(),
        args: vec![
            "-NoProfile".to_string(),
            "-NonInteractive".to_string(),
            "-Command".to_string(),
            format!(
                "$ErrorActionPreference = 'Stop'; Start-Process -FilePath {} -WorkingDirectory {}",
                quote(&executable),
                quote(&copy.root.join("current"))
            ),
        ],
        cwd: None,
        env: Vec::new(),
    }
}

#[cfg(any(target_os = "linux", test))]
pub fn resolve_linux_desktop_launch_from_cli(executable: &Path) -> CliResult<Launch> {
    let owning_app = executable
        .parent()
        .map(|bin_dir| js_path_resolve(&bin_dir.join("..").join("..").join("Ghostex")));
    let executable = [owning_app, Some(PathBuf::from("/opt/ghostex/Ghostex"))]
        .into_iter()
        .flatten()
        .find(|candidate| is_executable_file_sync(candidate))
        .ok_or_else(|| {
            CliError::Other(
                "Ghostex desktop app was not found. Install the Ghostex Linux desktop package."
                    .to_string(),
            )
        })?;
    Ok(Launch {
        command: executable.to_string_lossy().to_string(),
        args: Vec::new(),
        cwd: executable.parent().map(Path::to_path_buf),
        env: Vec::new(),
    })
}

/// Starts the desktop app with the link as its only argument. A running Ghostex takes the link from
/// that process, which then exits (apps/desktop/src/session_link_handoff.rs).
#[cfg(any(target_os = "linux", test))]
fn linux_session_link_launch(executable: &Path, link: &str) -> CliResult<Launch> {
    let mut launch = resolve_linux_desktop_launch_from_cli(executable)?;
    launch.args.push(link.to_string());
    Ok(launch)
}

#[cfg(target_os = "linux")]
pub fn open_session_link_command(link: &str) -> CliResult<()> {
    spawn_detached_desktop(&linux_session_link_launch(&current_cli_executable(), link)?)
}

#[cfg(any(target_os = "linux", test))]
pub fn is_wsl() -> bool {
    std::env::var_os("WSL_INTEROP").is_some()
        || std::env::var_os("WSL_DISTRO_NAME").is_some()
        || std::fs::read_to_string("/proc/sys/kernel/osrelease")
            .is_ok_and(|release| release.to_ascii_lowercase().contains("microsoft"))
}

#[cfg(any(target_os = "linux", test))]
fn linux_ghostex_window_id(listing: &str) -> Option<&str> {
    listing.lines().find_map(|line| {
        let mut fields = line.split_whitespace();
        let window_id = fields.next()?;
        let _desktop = fields.next()?;
        let window_class = fields.next()?;
        window_class
            .split('.')
            .any(|part| part.eq_ignore_ascii_case("ghostex"))
            .then_some(window_id)
    })
}

#[cfg(any(target_os = "linux", test))]
fn spawn_detached_desktop(launch: &Launch) -> CliResult<()> {
    let mut command = Command::new(&launch.command);
    command
        .args(&launch.args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Some(cwd) = launch.cwd.as_deref() {
        command.current_dir(cwd);
    }
    for (name, value) in &launch.env {
        command.env(name, value);
    }
    command.spawn().map_err(|error| {
        CliError::Other(format!(
            "Could not launch the Ghostex Linux desktop app: {error}"
        ))
    })?;
    Ok(())
}

/// Whether `exe` (a `/proc/<pid>/exe` link target) is a Ghostex desktop
/// process: the packaged runtime that the `Ghostex` bootstrap execs into, the
/// bootstrap itself while it installs the Chromium component, or a dev build.
/// The bare `Ghostex` name is only trusted next to the CEF helper so an
/// unrelated binary with that name does not count as the app.
#[cfg(any(target_os = "linux", test))]
pub fn is_linux_ghostex_desktop_executable(exe: &Path) -> bool {
    let Some(name) = exe.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    // An upgrade that replaced the binary on disk leaves the running process
    // with a " (deleted)" suffix; it is still the app.
    let name = name.strip_suffix(" (deleted)").unwrap_or(name);
    match name {
        "ghostex-gpui-runtime" | "ghostex-gpui" => true,
        "Ghostex" => exe
            .parent()
            .is_some_and(|dir| dir.join("ghostex-gpui-cef-helper").exists()),
        _ => false,
    }
}

#[cfg(any(target_os = "linux", test))]
fn linux_ghostex_desktop_process_running() -> bool {
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return false;
    };
    let own_pid = std::process::id();
    let own_ghostex_home = std::env::var("GHOSTEX_HOME").ok();
    let own_ghostex_home = own_ghostex_home
        .as_deref()
        .map(str::as_bytes)
        .filter(|home| !home.is_empty());
    entries.filter_map(Result::ok).any(|entry| {
        let file_name = entry.file_name();
        let Some(pid) = file_name.to_str().and_then(|name| name.parse::<u32>().ok()) else {
            return false;
        };
        if pid == own_pid {
            return false;
        }
        std::fs::read_link(entry.path().join("exe"))
            .is_ok_and(|exe| is_linux_ghostex_desktop_executable(&exe))
            && std::fs::read(entry.path().join("environ"))
                .is_ok_and(|environ| linux_environ_ghostex_home(&environ) == own_ghostex_home)
    })
}

/// CDXC:PlatformSupport 2026-11-14 WHY:
/// A Ghostex app started for another Ghostex home (a throwaway test gxserver's app, which runs with its own `GHOSTEX_HOME`) is not this user's app, so it must not count as "already running".
/// On 2026-11-14 three test-server apps from dev builds made the desktop entry print "already running" and exit, so the installed app would not start at all.
#[cfg(any(target_os = "linux", test))]
pub fn linux_environ_ghostex_home(environ: &[u8]) -> Option<&[u8]> {
    environ
        .split(|byte| *byte == 0)
        .find_map(|entry| entry.strip_prefix(b"GHOSTEX_HOME="))
        .filter(|home| !home.is_empty())
}

/// Raise the window of the Ghostex desktop process that is already running.
/// wmctrl needs an X11 window manager that publishes `_NET_CLIENT_LIST`; under
/// Wayland the Ghostex window lives on XWayland and compositors such as niri
/// do not publish that list there, so wmctrl cannot even inspect windows. That
/// case is reported, not treated as "not running".
#[cfg(any(target_os = "linux", test))]
fn activate_running_linux_desktop() -> CliResult<()> {
    let listing = Command::new("wmctrl").args(["-l", "-x"]).output();
    let listing = match listing {
        Ok(listing) if listing.status.success() => listing,
        _ => {
            println!(
                "Ghostex is already running. Switch to its window from your desktop; raising it from here needs an X11 session with wmctrl installed."
            );
            return Ok(());
        }
    };
    let windows = String::from_utf8_lossy(&listing.stdout);
    let Some(window_id) = linux_ghostex_window_id(&windows) else {
        println!("Ghostex is already running and its window is not open yet.");
        return Ok(());
    };
    let status = Command::new("wmctrl")
        .args(["-i", "-a", window_id])
        .status()
        .map_err(|error| {
            CliError::Other(format!(
                "Could not activate the Ghostex Linux window: {error}"
            ))
        })?;
    if !status.success() {
        return Err(CliError::Other(
            "Could not activate the existing Ghostex Linux window.".to_string(),
        ));
    }
    Ok(())
}

/// Checks whether a local X11 display (`:0`, `:0.0`, `:99`) accepts a unix or
/// abstract socket connection. Remote/TCP displays return `None` so the desktop
/// app validates them itself.
#[cfg(any(target_os = "linux", test))]
fn local_linux_x11_display_unreachable_reason(display: &str) -> Option<String> {
    #[cfg(target_os = "linux")]
    {
        use std::os::linux::net::SocketAddrExt as _;
        use std::os::unix::net::{SocketAddr, UnixStream};

        let number = display
            .strip_prefix(':')?
            .split('.')
            .next()
            .filter(|number| {
                !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit())
            })?;
        let socket_path = format!("/tmp/.X11-unix/X{number}");
        if UnixStream::connect(&socket_path).is_ok() {
            return None;
        }
        if let Ok(abstract_addr) = SocketAddr::from_abstract_name(socket_path.as_bytes()) {
            if UnixStream::connect_addr(&abstract_addr).is_ok() {
                return None;
            }
        }
        let error = UnixStream::connect(&socket_path).err().map_or_else(
            || "no X server answered".to_string(),
            |error| error.to_string(),
        );
        Some(error)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = display;
        None
    }
}

/// CDXC:PlatformSupport 2026-09-11 WHY:
/// The desktop entry runs `ghostex` with no arguments, and this used to decide whether the app was running by listing X11 windows with wmctrl, failing outright when the listing failed.
/// On Wayland compositors without an EWMH client list on XWayland (niri, GitHub issue #123) that meant Ghostex never launched at all.
/// Whether the app is running is now read from /proc, which does not depend on the display server; wmctrl is only used to raise a window that is known to exist, so it is a weak package dependency, not a hard one.
#[cfg(any(target_os = "linux", test))]
fn activate_or_launch_linux_desktop() -> CliResult<()> {
    if linux_ghostex_desktop_process_running() {
        return activate_running_linux_desktop();
    }
    // The desktop app itself renders through X11 (XWayland on Wayland
    // sessions), so a missing or unreachable local DISPLAY means it cannot start.
    let display = std::env::var("DISPLAY")
        .ok()
        .map(|display| display.trim().to_string())
        .filter(|display| !display.is_empty());
    let Some(display) = display else {
        return Err(CliError::Other(
            "Ghostex desktop needs an X11 DISPLAY (XWayland on Wayland sessions) to start."
                .to_string(),
        ));
    };
    if let Some(error) = local_linux_x11_display_unreachable_reason(&display) {
        return Err(CliError::Other(format!(
            "Ghostex could not connect to the X11 display {display:?} ({error}). Start Ghostex from a graphical session with X11 or XWayland running."
        )));
    }
    let launch = resolve_linux_desktop_launch_from_cli(&current_cli_executable())?;
    spawn_detached_desktop(&launch)
}

pub fn resolve_ghostex_desktop_launch() -> CliResult<Launch> {
    #[cfg(target_os = "macos")]
    {
        Ok(resolve_macos_desktop_launch(&current_cli_executable()))
    }
    #[cfg(target_os = "windows")]
    {
        if let Some(copy) = ghostex_paths::portable::current() {
            return Ok(resolve_windows_portable_desktop_launch(copy));
        }
        return Ok(resolve_windows_desktop_launch());
    }
    #[cfg(target_os = "linux")]
    {
        if is_wsl() {
            return Ok(resolve_windows_desktop_launch());
        }
        return resolve_linux_desktop_launch_from_cli(&current_cli_executable());
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    {
        Err(CliError::Other(
            "Launching the Ghostex desktop app from ghostex/gx is not supported on this platform."
                .to_string(),
        ))
    }
}

pub fn ghostex_desktop_command() -> CliResult<()> {
    #[cfg(target_os = "linux")]
    if !is_wsl() {
        return activate_or_launch_linux_desktop();
    }
    let launch = resolve_ghostex_desktop_launch()?;
    run_interactive_process(
        &launch.command,
        &launch.args,
        launch.cwd.as_deref(),
        &launch.env,
    )?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Zehn prompt search (`gx find`) and ghostex-history (`gx h`)
// ---------------------------------------------------------------------------

/*
CDXC:PromptSearch 2026-08-20:
Zehn is no longer a separate Zig binary that Ghostex bundles and spawns. It is a
Rust crate compiled into this one, so `gx f` runs the picker in-process: no
`bin/zehn` to stage, no Zig toolchain in the release path, and the Find GUI
shares the exact same scanner, matcher, and ranking through the same crate.
*/
pub fn zehn_search_command(args: &[String]) -> CliResult<()> {
    /*
    CDXC:PromptSearch 2026-08-07-09:18:
    `ghostex find` must give Zehn the exact Ghostex CLI executable that launched
    it. Zehn can then request agent-session focus through the authenticated
    gxserver control path without PATH discovery or coupling itself to Ghostex
    storage/protocol internals. In-process, that is simply an env var on self.
    */
    std::env::set_var(
        "GHOSTEX_CLI_EXECUTABLE",
        current_cli_executable().as_os_str(),
    );
    let zehn_args = resolve_zehn_search_args(args);
    if !crate::ghostex_cli::args::asks_for_help(args) {
        report_terminal_find_opened();
    }
    // Read chats from outside Ghostex off: only the chats Ghostex started
    // (CDXC:AgentDataAccess 2026-11-29 in agent_data_access.rs).
    let scope = crate::agent_data_access::session_scope(&crate::paths::get_gxserver_paths(None));
    let code = ghostex_find::cli::run_scoped(&zehn_args, scope);
    if code != 0 {
        crate::ghostex_cli::set_exit_code(code);
    }
    Ok(())
}

/// CDXC:Telemetry 2026-12-06 WHY: the picker searches in this process, so gxserver never sees it;
/// this hands it `feature.used` `prompt_find` `opened` (`cli`), which it checks and sends only
/// when analytics allow it (server/src/telemetry/client_events.rs). Fire and forget on a thread,
/// so a stopped or slow gxserver never delays the picker.
fn report_terminal_find_opened() {
    let _ = std::thread::Builder::new()
        .name("ghostex-find-ping".to_string())
        .spawn(|| {
            let _ = crate::ghostex_cli::rpc::call_gxserver_flat_body(
                "/api/recordClientEvent",
                &json!({
                    "event": "feature.used",
                    "properties": { "feature": "prompt_find", "action": "opened", "client": "cli" },
                }),
                &Flags::default(),
            );
        });
}

pub fn history_command(args: &[String]) -> CliResult<()> {
    /*
    Forward all args to ghostex-history so --agent, --list, --home, and future
    transcript-viewer flags stay owned by the Rust TUI. `gx h` resumes with the
    same Accept All policy that `gx find` passes to Zehn.
    */
    let launch = resolve_ghostex_history_launch()?;
    let history_args = resolve_ghostex_history_args(args);
    let mut full_args = launch.args.clone();
    full_args.extend(history_args);
    run_interactive_process(
        &launch.command,
        &full_args,
        launch.cwd.as_deref(),
        &launch.env,
    )?;
    Ok(())
}

pub fn resolve_ghostex_history_launch() -> CliResult<Launch> {
    let explicit_bin = std::env::var("GHOSTEX_HISTORY_BIN")
        .unwrap_or_default()
        .trim()
        .to_string();
    if !explicit_bin.is_empty() {
        return Ok(Launch {
            command: explicit_bin,
            args: Vec::new(),
            cwd: None,
            env: Vec::new(),
        });
    }
    let cli_dir = cli_dir();
    for root in default_launch_roots(&cli_dir) {
        if let Some(launch) = resolve_ghostex_history_launch_from_root(&root) {
            return Ok(launch);
        }
    }
    Err(CliError::Other(
        "ghostex-history was not found. Build or reinstall Ghostex so Web/bin/ghostex-history is staged, run from a source checkout with apps/history-cli/Cargo.toml, or set GHOSTEX_HISTORY_BIN.".to_string(),
    ))
}

pub fn resolve_ghostex_history_launch_from_root(root: &Path) -> Option<Launch> {
    let plain = |command: &Path| Launch {
        command: command.to_string_lossy().to_string(),
        args: Vec::new(),
        cwd: None,
        env: Vec::new(),
    };
    let bundled_bin = root.join("bin").join("ghostex-history");
    if file_exists_sync(&bundled_bin) {
        return Some(plain(&bundled_bin));
    }
    let manifest_path = root.join("apps").join("history-cli").join("Cargo.toml");
    if file_exists_sync(&manifest_path) {
        /*
        Local `gx h` should reflect source edits immediately. Prefer Cargo over
        target/debug when a source manifest is present so a stale development
        binary cannot mask transcript UI fixes during verification.
        */
        return Some(Launch {
            command: "cargo".to_string(),
            args: vec![
                "run".to_string(),
                "--quiet".to_string(),
                "--manifest-path".to_string(),
                manifest_path.to_string_lossy().to_string(),
                "--".to_string(),
            ],
            cwd: None,
            env: Vec::new(),
        });
    }
    let debug_bin = root
        .join("apps")
        .join("history-cli")
        .join("target")
        .join("debug")
        .join("ghostex-history");
    let release_bin = root
        .join("apps")
        .join("history-cli")
        .join("target")
        .join("release")
        .join("ghostex-history");
    if file_exists_sync(&release_bin) {
        return Some(plain(&release_bin));
    }
    if file_exists_sync(&debug_bin) {
        return Some(plain(&debug_bin));
    }
    None
}

fn read_agent_accept_all_enabled() -> bool {
    let result = call_gxserver_rpc("/api/readAgentSettings", &json!({}), &Flags::default()).ok();
    let db_persisted = result
        .as_ref()
        .filter(|value| value.get("isPersisted").and_then(Value::as_bool) == Some(true))
        .and_then(|value| value.get("settings"))
        .and_then(|settings| settings.get("agentAcceptAllEnabled"))
        .and_then(Value::as_bool);
    let paths = crate::paths::get_gxserver_paths(None);
    let file_value = crate::agents::read_shared_settings_accept_all_enabled(&paths.app_config_dir);
    crate::agents::resolve_global_accept_all_enabled(file_value, db_persisted)
}

pub fn resolve_zehn_search_args(args: &[String]) -> Vec<String> {
    if has_zehn_accept_all_override(args) {
        return args.to_vec();
    }
    apply_zehn_accept_all_args(args, read_agent_accept_all_enabled())
}

pub fn resolve_ghostex_history_args(args: &[String]) -> Vec<String> {
    if has_zehn_accept_all_override(args) {
        return args.to_vec();
    }
    apply_zehn_accept_all_args(args, read_agent_accept_all_enabled())
}

pub fn apply_zehn_accept_all_args(args: &[String], accept_all_enabled: bool) -> Vec<String> {
    if has_zehn_accept_all_override(args) || !accept_all_enabled {
        return args.to_vec();
    }
    let mut with_accept_all = vec!["--accept-all".to_string()];
    with_accept_all.extend(args.to_vec());
    with_accept_all
}

pub fn has_zehn_accept_all_override(args: &[String]) -> bool {
    args.iter()
        .any(|arg| arg == "--accept-all" || arg == "--no-accept-all")
}

// ---------------------------------------------------------------------------
// Beads compatibility passthrough (`gx bd`)
// ---------------------------------------------------------------------------

pub fn beads_command(args: &[String]) -> CliResult<()> {
    let launch = resolve_system_beads_launch()?;
    let mut full_args = launch.args.clone();
    full_args.extend(args.to_vec());
    let cwd = std::env::current_dir().ok();
    run_interactive_process(&launch.command, &full_args, cwd.as_deref(), &launch.env)?;
    Ok(())
}

pub fn resolve_system_beads_launch() -> CliResult<Launch> {
    let bd = crate::toolchain::require_system_bd().map_err(CliError::Other)?;
    Ok(Launch {
        command: bd.executable_path,
        args: Vec::new(),
        cwd: None,
        env: Vec::new(),
    })
}

// ---------------------------------------------------------------------------
// gxserver CLI passthrough (`gx server ...`)
// ---------------------------------------------------------------------------

pub fn run_gxserver_cli_command(args: &[String]) -> CliResult<()> {
    let launch = resolve_gxserver_cli_launch()?;
    let mut full_args = launch.args.clone();
    full_args.extend(args.to_vec());
    run_interactive_process(
        &launch.command,
        &full_args,
        launch.cwd.as_deref(),
        &launch.env,
    )?;
    Ok(())
}

pub fn resolve_gxserver_cli_launch() -> CliResult<Launch> {
    let explicit_cli = std::env::var("GHOSTEX_GXSERVER_CLI")
        .or_else(|_| std::env::var("GHOSTEX_GXSERVER_BIN"))
        .unwrap_or_default()
        .trim()
        .to_string();
    if !explicit_cli.is_empty() {
        return resolve_gxserver_cli_launch_for_path(Path::new(&explicit_cli), true);
    }

    let cli_dir = cli_dir();
    /*
    The Rust CLI ships as a `ghostex` binary next to the real `gxserver`
    binary (where the Node CLI resolved its sibling node entrypoint), so the
    sibling native binary wins before the shared root fallbacks.
    */
    let sibling = cli_dir.join(if cfg!(windows) {
        "gxserver.exe"
    } else {
        "gxserver"
    });
    if file_exists_sync(&sibling) {
        return resolve_gxserver_cli_launch_for_path(&sibling, false);
    }

    for root in default_launch_roots(&cli_dir) {
        if let Some(launch) = resolve_gxserver_cli_launch_from_root(&root)? {
            return Ok(launch);
        }
    }

    Err(CliError::Other(
        "Bundled gxserver binary is missing. Rebuild or reinstall Ghostex so Web/gxserver is present, or set GHOSTEX_GXSERVER_CLI/BIN for an explicit source/reference daemon.".to_string(),
    ))
}

pub fn resolve_gxserver_cli_launch_from_root(root: &Path) -> CliResult<Option<Launch>> {
    let binary = if cfg!(windows) {
        "gxserver.exe"
    } else {
        "gxserver"
    };
    /*
    `gx server ...` must prefer the packaged gxserver binary. Remote Ubuntu
    packages are standalone gxserver roots rather than macOS Web roots, so
    root/bin/gxserver stays resolvable without a source checkout or PATH
    fallback. JavaScript CLI discovery comes only after the native binary.
    */
    for candidate in [
        root.join("gxserver").join("bin").join(binary),
        root.join("bin").join(binary),
        root.join("native")
            .join("macos")
            .join("ghostexHost")
            .join("Web")
            .join("gxserver")
            .join("bin")
            .join("gxserver"),
        root.join("gxserver")
            .join("dist")
            .join("src")
            .join("cli.js"),
        root.join("native")
            .join("macos")
            .join("ghostexHost")
            .join("Web")
            .join("gxserver")
            .join("dist")
            .join("src")
            .join("cli.js"),
    ] {
        if file_exists_sync(&candidate) {
            return resolve_gxserver_cli_launch_for_path(&candidate, false).map(Some);
        }
    }
    Ok(None)
}

pub fn resolve_gxserver_cli_launch_for_path(cli_path: &Path, explicit: bool) -> CliResult<Launch> {
    let resolved_path = resolve_gxserver_cli_path(cli_path, explicit);
    if !file_exists_sync(&resolved_path) {
        return Err(CliError::Other(format!(
            "gxserver CLI path does not exist: {}",
            resolved_path.display()
        )));
    }
    if resolved_path.extension().and_then(|ext| ext.to_str()) == Some("js") {
        // The Node CLI ran .js entrypoints with its own process.execPath; the
        // Rust CLI is not a Node runtime, so JavaScript daemons run via node.
        return Ok(Launch {
            command: "node".to_string(),
            args: vec![resolved_path.to_string_lossy().to_string()],
            cwd: None,
            env: Vec::new(),
        });
    }
    if !is_executable_file_sync(&resolved_path) {
        return Err(CliError::Other(format!(
            "gxserver binary is not executable: {}",
            resolved_path.display()
        )));
    }
    Ok(Launch {
        command: resolved_path.to_string_lossy().to_string(),
        args: Vec::new(),
        cwd: None,
        env: Vec::new(),
    })
}

pub fn resolve_gxserver_cli_path(cli_path: &Path, explicit: bool) -> PathBuf {
    let normalized_path = cli_path.to_string_lossy().trim().to_string();
    if normalized_path.is_empty() {
        return js_path_resolve(Path::new(""));
    }
    let normalized = PathBuf::from(&normalized_path);
    if normalized.is_absolute() || !explicit {
        return js_path_resolve(&normalized);
    }
    /*
    Explicit GHOSTEX_GXSERVER_CLI/BIN selections use the current shell and
    source-root hints so developers can point `gx server ...` at either
    server/target/debug/gxserver or a TypeScript CLI without falling back
    when the selected path is wrong.
    */
    let source_root = find_ghostex_source_root(None);
    let candidates = unique_paths(&[
        std::env::current_dir()
            .ok()
            .map(|cwd| cwd.join(&normalized)),
        env_path("GHOSTEX_SOURCE_ROOT").map(|root| root.join(&normalized)),
        env_path("ghostex_REPO_ROOT").map(|root| root.join(&normalized)),
        source_root.map(|root| root.join(&normalized)),
    ]);
    candidates
        .into_iter()
        .find(|candidate| file_exists_sync(candidate))
        .unwrap_or_else(|| js_path_resolve(&normalized))
}

// ---------------------------------------------------------------------------
// Bare-path detection for `ghostex <path...>`
// ---------------------------------------------------------------------------

/// Private copy of parseVsCodePathPosition (owned by the editors module):
/// strips up to two trailing `:<line>`/`:<column>` positive-integer segments.
fn parse_vscode_path_position(value: &str) -> (String, Option<u64>, Option<u64>) {
    fn split_position_tail(text: &str) -> Option<(&str, u64)> {
        let index = text.rfind(':')?;
        let (head, tail) = (&text[..index], &text[index + 1..]);
        if head.is_empty() || tail.is_empty() {
            return None;
        }
        if !tail.starts_with(|c: char| ('1'..='9').contains(&c))
            || !tail.chars().all(|c| c.is_ascii_digit())
        {
            return None;
        }
        Some((head, tail.parse().ok()?))
    }

    let mut path = value;
    let mut numbers: Vec<u64> = Vec::new();
    for _ in 0..2 {
        match split_position_tail(path) {
            Some((head, number)) => {
                path = head;
                numbers.push(number);
            }
            None => break,
        }
    }
    numbers.reverse();
    match numbers.as_slice() {
        [line, column] => (path.to_string(), Some(*line), Some(*column)),
        [line] => (path.to_string(), Some(*line), None),
        _ => (path.to_string(), None, None),
    }
}

pub fn is_existing_bare_path_argument(value: &str) -> bool {
    if value.is_empty() || value.starts_with('-') {
        return false;
    }
    let (path, _line, _column) = parse_vscode_path_position(value);
    js_path_resolve(Path::new(&path)).exists()
}

#[cfg(test)]
mod tests {
    use super::*;

    // Deleted when the returned guard drops, so a test run leaves nothing in the temp folder (leak audit row 13).
    fn temp_root(name: &str) -> tempfile::TempDir {
        tempfile::Builder::new()
            .prefix(&format!("gx-cli-launchers-{name}-"))
            .tempdir()
            .expect("create temp root")
    }

    fn touch(path: &Path) {
        std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
        std::fs::write(path, b"").expect("write");
    }

    #[cfg(unix)]
    fn make_executable(path: &Path) {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    }

    #[test]
    fn shell_quote_always_wraps_and_escapes() {
        assert_eq!(shell_quote("simple"), "'simple'");
        assert_eq!(shell_quote("it's"), "'it'\\''s'");
        assert_eq!(shell_quote(""), "''");
    }

    #[test]
    fn shell_word_matches_js_charset() {
        assert_eq!(shell_word("/bin/zsh"), "/bin/zsh");
        assert_eq!(shell_word("a_b@%+=:,./-9"), "a_b@%+=:,./-9");
        assert_eq!(shell_word("has space"), "'has space'");
        assert_eq!(shell_word(""), "''");
        assert_eq!(shell_word("semi;colon"), "'semi;colon'");
    }

    #[test]
    fn shell_launch_is_pinned_to_zsh_on_darwin() {
        let launch = resolve_cli_interactive_shell_launch_impl(true, Some("/bin/fish"), &|_| true);
        assert_eq!(
            launch,
            ShellLaunch {
                command_flag: "-lc".to_string(),
                executable: "/bin/zsh".to_string(),
                login_flag: "-l".to_string(),
            }
        );
    }

    #[test]
    fn shell_launch_resolves_posix_candidates_off_darwin() {
        // Supported $SHELL wins when executable.
        let launch =
            resolve_cli_interactive_shell_launch_impl(false, Some("/usr/bin/zsh"), &|_| true);
        assert_eq!(launch.executable, "/usr/bin/zsh");
        assert_eq!(launch.command_flag, "-lc");
        assert_eq!(launch.login_flag, "-l");
        // Unsupported $SHELL is skipped entirely.
        let launch =
            resolve_cli_interactive_shell_launch_impl(false, Some("/usr/bin/fish"), &|_| true);
        assert_eq!(launch.executable, "/bin/bash");
        // Non-login shells use plain -c and no login flag.
        let launch = resolve_cli_interactive_shell_launch_impl(false, None, &|candidate| {
            candidate == "/bin/sh"
        });
        assert_eq!(launch.executable, "/bin/sh");
        assert_eq!(launch.command_flag, "-c");
        assert_eq!(launch.login_flag, "");
        // Nothing executable falls back to the first candidate.
        let launch = resolve_cli_interactive_shell_launch_impl(false, None, &|_| false);
        assert_eq!(launch.executable, "/bin/bash");
    }

    #[test]
    fn unique_strings_trims_and_dedupes() {
        let values: Vec<String> = ["/bin/bash", " /bin/bash ", "", "  ", "/bin/sh"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert_eq!(unique_strings(&values), vec!["/bin/bash", "/bin/sh"]);
    }

    #[test]
    fn unique_paths_normalizes_and_dedupes() {
        let root_dir = temp_root("unique-paths");
        let root = root_dir.path();
        let with_dots = root.join("a").join("..").join("b");
        let plain = root.join("b");
        let unique = unique_paths(&[Some(with_dots), None, Some(plain.clone()), Some(plain)]);
        assert_eq!(unique.len(), 1);
        assert!(unique[0].ends_with("b"));
    }

    #[test]
    fn accept_all_args_only_prepend_without_override() {
        let args: Vec<String> = vec!["--list".to_string()];
        assert_eq!(
            apply_zehn_accept_all_args(&args, true),
            vec!["--accept-all", "--list"]
        );
        assert_eq!(apply_zehn_accept_all_args(&args, false), vec!["--list"]);
        let overridden: Vec<String> = vec!["--no-accept-all".to_string()];
        assert_eq!(
            apply_zehn_accept_all_args(&overridden, true),
            vec!["--no-accept-all"]
        );
        assert!(has_zehn_accept_all_override(&overridden));
        assert!(!has_zehn_accept_all_override(&args));
    }

    #[test]
    fn parse_vscode_path_position_matches_js_regex() {
        assert_eq!(
            parse_vscode_path_position("src/main.rs:12:34"),
            ("src/main.rs".to_string(), Some(12), Some(34))
        );
        assert_eq!(
            parse_vscode_path_position("src/main.rs:12"),
            ("src/main.rs".to_string(), Some(12), None)
        );
        assert_eq!(
            parse_vscode_path_position("src/main.rs"),
            ("src/main.rs".to_string(), None, None)
        );
        // Zero-leading segments are not positions.
        assert_eq!(
            parse_vscode_path_position("file:012"),
            ("file:012".to_string(), None, None)
        );
        // Only the trailing two numeric groups strip.
        assert_eq!(
            parse_vscode_path_position("a:1:2:3"),
            ("a:1".to_string(), Some(2), Some(3))
        );
        // The path itself must stay non-empty.
        assert_eq!(
            parse_vscode_path_position(":12"),
            (":12".to_string(), None, None)
        );
    }

    #[test]
    fn bare_path_argument_requires_existing_path() {
        let root_dir = temp_root("bare-path");
        let root = root_dir.path();
        let file = root.join("notes.txt");
        touch(&file);
        let arg = format!("{}:3:4", file.display());
        assert!(is_existing_bare_path_argument(&arg));
        assert!(is_existing_bare_path_argument(&file.display().to_string()));
        assert!(!is_existing_bare_path_argument(&format!(
            "{}-missing",
            file.display()
        )));
        assert!(!is_existing_bare_path_argument("--flag"));
        assert!(!is_existing_bare_path_argument(""));
    }

    #[test]
    fn history_launch_prefers_bundled_then_manifest_then_targets() {
        let root_dir = temp_root("history");
        let root = root_dir.path();
        assert!(resolve_ghostex_history_launch_from_root(&root).is_none());

        let release = root
            .join("apps")
            .join("history-cli")
            .join("target")
            .join("release")
            .join("ghostex-history");
        touch(&release);
        let launch = resolve_ghostex_history_launch_from_root(&root).expect("release launch");
        assert_eq!(launch.command, release.to_string_lossy());
        assert!(launch.args.is_empty());

        let manifest = root.join("apps").join("history-cli").join("Cargo.toml");
        touch(&manifest);
        let launch = resolve_ghostex_history_launch_from_root(&root).expect("cargo launch");
        assert_eq!(launch.command, "cargo");
        assert_eq!(
            launch.args,
            vec![
                "run",
                "--quiet",
                "--manifest-path",
                manifest.to_string_lossy().as_ref(),
                "--"
            ]
        );

        let bundled = root.join("bin").join("ghostex-history");
        touch(&bundled);
        let launch = resolve_ghostex_history_launch_from_root(&root).expect("bundled launch");
        assert_eq!(launch.command, bundled.to_string_lossy());
    }

    #[test]
    fn desktop_launch_opens_the_bundle_that_owns_the_cli() {
        let executable = Path::new("/Applications/Ghostex Dev.app/Contents/Resources/CLI/ghostex");
        let launch = resolve_macos_desktop_launch(executable);
        assert_eq!(launch.command, "/usr/bin/open");
        assert_eq!(launch.args, vec!["/Applications/Ghostex Dev.app"]);
    }

    #[test]
    fn desktop_launch_uses_the_gpui_bundle_id_outside_an_app_bundle() {
        let launch = resolve_macos_desktop_launch(Path::new("/usr/local/bin/ghostex"));
        assert_eq!(launch.args, vec!["-b", "com.madda.ghostex.gpui"]);
    }

    #[test]
    fn windows_desktop_launch_activates_or_starts_the_installed_app() {
        let launch = resolve_windows_desktop_launch();
        assert_eq!(launch.command, "powershell.exe");
        assert_eq!(
            &launch.args[..3],
            ["-NoProfile", "-NonInteractive", "-Command"]
        );
        let script = launch.args.last().expect("PowerShell script");
        assert!(script.contains("Get-Process -Name 'Ghostex'"));
        assert!(script.contains("SetForegroundWindow"));
        assert!(script.contains("$env:ProgramW6432"));
        assert!(script.contains("Start-Process -FilePath $executable"));
    }

    #[test]
    fn linux_session_link_starts_the_app_with_the_link_alone() {
        let root_dir = temp_root("link-launch");
        let root = root_dir.path();
        let app = root.join("Ghostex");
        let cli = root.join("gxserver/bin/ghostex");
        std::fs::create_dir_all(cli.parent().expect("a folder")).expect("folders");
        std::fs::write(&app, "#!/bin/sh\n").expect("the app");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(&app, std::fs::Permissions::from_mode(0o755))
                .expect("permissions");
        }
        let link = "ghostex://session/S1:P2:G3";
        let launch = linux_session_link_launch(&cli, link).expect("a launch");
        assert_eq!(launch.args, vec![link.to_string()]);
        assert!(launch.command.ends_with("Ghostex"), "{}", launch.command);
    }

    #[test]
    fn linux_desktop_launch_resolves_the_app_owning_the_cli() {
        let root_dir = temp_root("linux-desktop");
        let root = root_dir.path();
        let cli = root.join("Ghostex/gxserver/bin/ghostex");
        let app = root.join("Ghostex/Ghostex");
        touch(&cli);
        touch(&app);
        #[cfg(unix)]
        make_executable(&app);

        let launch = resolve_linux_desktop_launch_from_cli(&cli).expect("Linux app launch");
        assert_eq!(launch.command, app.to_string_lossy());
        assert_eq!(launch.cwd, app.parent().map(Path::to_path_buf));
    }

    #[test]
    fn linux_window_listing_matches_only_the_ghostex_window_class() {
        let _activation_entrypoint = activate_or_launch_linux_desktop as fn() -> CliResult<()>;
        let _running_activation = activate_running_linux_desktop as fn() -> CliResult<()>;
        let _process_probe = linux_ghostex_desktop_process_running as fn() -> bool;
        let _wsl_detector = is_wsl as fn() -> bool;
        assert!(is_linux_ghostex_desktop_executable(Path::new(
            "/opt/ghostex/ghostex-gpui-runtime"
        )));
        assert!(is_linux_ghostex_desktop_executable(Path::new(
            "/opt/ghostex/ghostex-gpui-runtime (deleted)"
        )));
        assert!(!is_linux_ghostex_desktop_executable(Path::new(
            "/opt/ghostex/ghostex-gpui-cef-helper"
        )));
        assert!(!is_linux_ghostex_desktop_executable(Path::new(
            "/usr/bin/Ghostex"
        )));
        let listing =
            "0x01  0 code.Code host Editor - Ghostex\n0x02  0 ghostex.Ghostex host Ghostex\n";
        assert_eq!(linux_ghostex_window_id(listing), Some("0x02"));
        assert_eq!(
            linux_ghostex_window_id("0x01  0 code.Code host Ghostex"),
            None
        );
    }

    #[test]
    fn gxserver_launch_prefers_native_binary_and_supports_js_fallback() {
        let root_dir = temp_root("gxserver");
        let root = root_dir.path();
        assert!(resolve_gxserver_cli_launch_from_root(&root)
            .expect("no launch")
            .is_none());

        let js_cli = root
            .join("gxserver")
            .join("dist")
            .join("src")
            .join("cli.js");
        touch(&js_cli);
        let launch = resolve_gxserver_cli_launch_from_root(&root)
            .expect("js launch")
            .expect("some");
        assert_eq!(launch.command, "node");
        assert_eq!(launch.args, vec![js_cli.to_string_lossy().to_string()]);

        let bin = root.join("bin").join("gxserver");
        touch(&bin);
        #[cfg(unix)]
        {
            // A staged but non-executable binary is a hard error, not a fallback.
            let error = resolve_gxserver_cli_launch_from_root(&root).expect_err("not executable");
            assert!(error
                .to_string()
                .starts_with("gxserver binary is not executable: "));
            make_executable(&bin);
        }
        let launch = resolve_gxserver_cli_launch_from_root(&root)
            .expect("bin launch")
            .expect("some");
        assert_eq!(launch.command, bin.to_string_lossy());
        assert!(launch.args.is_empty());

        let nested = root.join("gxserver").join("bin").join("gxserver");
        touch(&nested);
        #[cfg(unix)]
        make_executable(&nested);
        let launch = resolve_gxserver_cli_launch_from_root(&root)
            .expect("nested launch")
            .expect("some");
        assert_eq!(launch.command, nested.to_string_lossy());
    }

    #[test]
    fn gxserver_launch_for_missing_path_matches_js_error() {
        let root_dir = temp_root("gxserver-missing");
        let root = root_dir.path();
        let missing = root.join("gxserver-nope");
        let error = resolve_gxserver_cli_launch_for_path(&missing, false).expect_err("missing");
        assert_eq!(
            error.to_string(),
            format!("gxserver CLI path does not exist: {}", missing.display())
        );
    }

    /// gxserver's realpath inside its app bundle maps back to the package's `bin`, where the
    /// `ghostex` link is; in the Ghostex.app bundle that is still `Resources/CLI/ghostex`.
    #[cfg(unix)]
    #[test]
    fn a_gxserver_inside_its_app_bundle_finds_the_cli_of_its_package() {
        let package = Path::new("/Applications/Ghostex.app/Contents/Resources/Web/gxserver");
        let bundled = package.join("GhostexServer.app/Contents/MacOS/gxserver");
        assert_eq!(package_bin_dir(&bundled), Some(package.join("bin")));
        assert_eq!(
            package_bin_dir(&package.join("bin/gxserver")),
            Some(package.join("bin"))
        );
        assert_eq!(
            package_bin_dir(Path::new("/opt/Contents/MacOS/gxserver")),
            Some(PathBuf::from("/opt/Contents/MacOS"))
        );

        let root_dir = temp_root("bundled-gxserver");

        let root = root_dir.path();
        let resources = root.join("Ghostex.app/Contents/Resources");
        let web_package = resources.join("Web/gxserver");
        let program = web_package.join("GhostexServer.app/Contents/MacOS/gxserver");
        std::fs::create_dir_all(program.parent().unwrap()).unwrap();
        std::fs::create_dir_all(web_package.join("bin")).unwrap();
        std::fs::create_dir_all(resources.join("CLI")).unwrap();
        std::fs::write(&program, "").unwrap();
        std::fs::write(resources.join("CLI/ghostex"), "").unwrap();
        std::os::unix::fs::symlink(
            "../GhostexServer.app/Contents/MacOS/gxserver",
            web_package.join("bin/gxserver"),
        )
        .unwrap();
        std::os::unix::fs::symlink("gxserver", web_package.join("bin/ghostex")).unwrap();
        let expected = if cfg!(target_os = "macos") {
            resources.join("CLI/ghostex")
        } else {
            web_package.join("bin/ghostex")
        };
        assert_eq!(merged_cli_entry(&program), Some(expected));
        let remote = root.join("gxserver/current");
        let remote_program = remote.join("GhostexServer.app/Contents/MacOS/gxserver");
        std::fs::create_dir_all(remote_program.parent().unwrap()).unwrap();
        std::fs::create_dir_all(remote.join("bin")).unwrap();
        std::fs::write(&remote_program, "").unwrap();
        std::os::unix::fs::symlink(
            "../GhostexServer.app/Contents/MacOS/gxserver",
            remote.join("bin/gxserver"),
        )
        .unwrap();
        std::os::unix::fs::symlink("gxserver", remote.join("bin/ghostex")).unwrap();
        assert_eq!(
            merged_cli_entry(&remote_program),
            Some(remote.join("bin/ghostex"))
        );
    }

    #[test]
    fn find_ghostex_source_root_walks_up_to_marker() {
        let root_dir = temp_root("source-root");
        let root = root_dir.path();
        touch(&root.join("scripts").join("ghostex-cli.mjs"));
        let nested = root.join("a").join("b");
        std::fs::create_dir_all(&nested).expect("mkdir");
        let canonical_root = std::fs::canonicalize(&root).expect("canonical root");
        assert_eq!(
            find_ghostex_source_root(Some(&std::fs::canonicalize(&nested).expect("nested"))),
            Some(canonical_root)
        );
        let unrelated_dir = temp_root("source-root-miss");
        let unrelated = unrelated_dir.path();
        assert_eq!(
            find_ghostex_source_root(Some(&std::fs::canonicalize(&unrelated).expect("unrelated"))),
            None
        );
    }

    #[test]
    fn bundled_web_resource_roots_prefer_sibling_web_folder() {
        let root_dir = temp_root("web-roots");
        let cli_dir = root_dir
            .path()
            .join("Contents")
            .join("Resources")
            .join("CLI");
        std::fs::create_dir_all(&cli_dir).expect("mkdir");
        let roots = ghostex_bundled_web_resource_roots(&cli_dir);
        assert_eq!(roots.len(), 2);
        assert!(roots[0].ends_with("Resources/Web") || roots[0].ends_with("Resources\\Web"));
        assert!(roots[1].ends_with("Resources"));
    }

    #[test]
    fn run_interactive_process_reports_exit_code_and_spawn_errors() {
        #[cfg(unix)]
        {
            let code = run_interactive_process(
                "/bin/sh",
                &["-c".to_string(), "exit 7".to_string()],
                None,
                &[],
            )
            .expect("run");
            assert_eq!(code, 7);
            crate::ghostex_cli::set_exit_code(0);
        }
        let error = run_interactive_process("definitely-not-a-real-binary-gx", &[], None, &[])
            .expect_err("spawn failure");
        assert_eq!(
            error.to_string(),
            "spawn definitely-not-a-real-binary-gx ENOENT"
        );
    }
}

/// Turns this process, started as one of the agents' own tool servers, into `ghostex-mcp` with
/// `args`: the small program beside gxserver that serves the same tools (server/agent-tools).
/// Returns when this install has none, and the caller serves them itself.
///
/// CDXC:Connectors 2026-12-28 WHY:
/// Chats start `ghostex connectors mcp` and `ghostex tools mcp`, never `ghostex-mcp` itself. A chat's host and its agent's settings keep that command for as long as the chat is open, also across an update or Go back to a version that has no such file: an open Codex chat whose agent started again after Go back would have lost Ghostex's tools. Every version knows these two commands. Windows can't replace a running process, so its copies stay the whole program.
pub fn become_agent_tools(args: &[&std::ffi::OsStr]) {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let Ok(program) = running_program() else {
            return;
        };
        let program = std::fs::canonicalize(&program).unwrap_or(program);
        if let Some(bin) = package_bin_dir(&program) {
            // Comes back only when it could not start.
            let _ = Command::new(bin.join("ghostex-mcp")).args(args).exec();
        }
    }
    #[cfg(not(unix))]
    let _ = args;
}

/// The `ghostex` CLI shipped beside the running gxserver, else `ghostex` on PATH: what gxserver
/// tells an agent it starts to run, so the CLI matches the gxserver it talks to (a shell's PATH
/// may find another Ghostex's).
pub(crate) fn sibling_cli_executable() -> String {
    let sibling = std::env::current_exe().ok().map(|gxserver| {
        let gxserver = std::fs::canonicalize(&gxserver).unwrap_or(gxserver);
        package_bin_dir(&gxserver)
            .unwrap_or_default()
            .join(if cfg!(windows) {
                "ghostex.exe"
            } else {
                "ghostex"
            })
    });
    sibling
        .filter(|cli| is_executable_file_sync(cli))
        .map(|cli| cli.to_string_lossy().into_owned())
        .unwrap_or_else(|| "ghostex".to_string())
}
