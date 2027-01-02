use super::{
    ResolvedWindowsTerminalBackend, WindowsTerminalBackendPreference, WindowsWslGhostexCliStatus,
    WindowsWslSetupPhase,
};
use std::{
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{Mutex, OnceLock},
};

use super::*;

#[derive(Default)]
pub(super) struct WindowsWslState {
    detection_complete: bool,
    requested_distribution: Option<String>,
    pub(super) distribution: Option<String>,
    auth_token: Option<String>,
    package_update_required: bool,
    gxserver_owner: Option<Child>,
}

pub(super) static STATE: OnceLock<Mutex<WindowsWslState>> = OnceLock::new();

pub(super) fn state() -> &'static Mutex<WindowsWslState> {
    STATE.get_or_init(|| Mutex::new(WindowsWslState::default()))
}

pub(in crate::windows_terminal_backend) fn reset() {
    if let Ok(mut state) = state().lock() {
        *state = WindowsWslState::default();
    }
}

pub(in crate::windows_terminal_backend) fn mark_package_update_required() {
    if let Ok(mut state) = state().lock() {
        state.package_update_required = true;
    }
}

pub(in crate::windows_terminal_backend) fn package_update_required() -> bool {
    state()
        .lock()
        .map(|state| state.package_update_required)
        .unwrap_or(false)
}

pub(in crate::windows_terminal_backend) fn record_native_app_dir() {
    super::native_package::record_app_dir();
}

pub(in crate::windows_terminal_backend) fn refresh_native_package_existing() -> Result<(), String> {
    super::native_package::record_app_dir();
    super::native_package::refresh_existing(false)
}

pub(in crate::windows_terminal_backend) fn auth_token() -> Option<String> {
    state().lock().ok()?.auth_token.clone()
}

pub(in crate::windows_terminal_backend) fn ghostex_cli_status()
-> Result<WindowsWslGhostexCliStatus, String> {
    /*
    CDXC:PlatformSupport 2026-08-10:
    Windows terminals and gxserver live in the selected WSL2 distribution,
    so Settings must inspect that distribution's app-managed package and
    public CLI links. The Win32 process PATH/HOME describe the CEF shell,
    not the environment where `ghostex` and `gx` run. Validate the resolved
    commands against the exact installed package inode so an unrelated
    same-named command is never reported as Ghostex-owned.
    */
    let ResolvedWindowsTerminalBackend::Wsl { distribution } =
        resolve(super::current_preference())?
    else {
        return Err("This feature requires the WSL environment. Native PowerShell supports Windows agents and project terminals.".into());
    };
    let paths = resolve_wsl_ghostex_paths(&distribution)?;
    let package_dir = paths.data_path("gxserver/package");
    let script = format!(
        r#"set -eu
package_dir={}
ghostex_target="$package_dir/bin/ghostex"
ghostex_candidate="$(command -v ghostex 2>/dev/null || true)"
gx_candidate="$(command -v gx 2>/dev/null || true)"
ghostex_path=
gx_path=
gx_usable=0
gx_blocked=0
if [ -n "$ghostex_candidate" ] && [ -x "$ghostex_target" ] && [ "$ghostex_candidate" -ef "$ghostex_target" ]; then
  ghostex_path="$ghostex_candidate"
fi
if [ -n "$gx_candidate" ]; then
  gx_path="$gx_candidate"
  if [ -x "$ghostex_target" ] && [ "$gx_candidate" -ef "$ghostex_target" ]; then
    gx_usable=1
  else
    gx_blocked=1
  fi
fi
skills_root="$HOME/.agents/skills"
printf '%s\n' \
  "$HOME" \
  "$ghostex_path" \
  "$gx_path" \
  "$gx_usable" \
  "$gx_blocked" \
  "$(test -f "$skills_root/ghostex/SKILL.md" && printf 1 || printf 0)"
"#,
        posix_single_quote(&package_dir),
    );
    let output = run_wsl_capture(&distribution, &script).ok_or_else(|| {
        "Could not inspect Ghostex CLI status inside the selected WSL2 distribution.".to_string()
    })?;
    let mut lines = output.lines();
    let home = lines
        .next()
        .and_then(validated_wsl_path)
        .ok_or_else(|| "WSL returned an invalid home directory.".to_string())?;
    let ghostex_path = validated_optional_wsl_path(lines.next())?;
    let gx_path = validated_optional_wsl_path(lines.next())?;
    let gx_usable = parse_status_flag(lines.next())?;
    let gx_blocked_by_existing_command = parse_status_flag(lines.next())?;
    // CDXC:AgentSkills 2026-11-20: only the `ghostex` skill is still bundled (Q4262); the retired ones are not probed.
    let skill_names = ["ghostex"];
    let mut skill_paths = Vec::with_capacity(skill_names.len());
    for skill_name in skill_names {
        let installed = parse_status_flag(lines.next())?;
        skill_paths.push(installed.then(|| format!("{home}/.agents/skills/{skill_name}/SKILL.md")));
    }
    if lines.next().is_some() {
        return Err("WSL returned an invalid Ghostex CLI status response.".to_string());
    }
    let mut skill_paths = skill_paths.into_iter();
    Ok(WindowsWslGhostexCliStatus {
        agent_guide_skill_path: skill_paths.next().flatten(),
        ghostex_path,
        gx_blocked_by_existing_command,
        gx_path,
        gx_usable,
    })
}

pub(in crate::windows_terminal_backend) fn ghostex_cli_invocation(
    args: &[&str],
) -> Result<(PathBuf, Vec<String>), String> {
    let ResolvedWindowsTerminalBackend::Wsl { distribution } =
        resolve(super::current_preference())?
    else {
        return Err("Select a WSL distribution before installing WSL agent skills.".to_string());
    };
    let cli = ghostex_cli_status()?.ghostex_path.ok_or_else(|| {
        "The Ghostex CLI is missing from the selected WSL distribution. Repair its Ghostex runtime before installing agent skills.".to_string()
    })?;
    let mut invocation = wsl_exec_args(&distribution)?;
    invocation.push(cli);
    invocation.extend(args.iter().map(|arg| (*arg).to_string()));
    Ok((PathBuf::from("wsl.exe"), invocation))
}

fn validated_optional_wsl_path(line: Option<&str>) -> Result<Option<String>, String> {
    let Some(path) = line else {
        return Err("WSL returned an invalid Ghostex CLI status response.".to_string());
    };
    if path.is_empty() {
        return Ok(None);
    }
    validated_wsl_path(path)
        .map(Some)
        .ok_or_else(|| "WSL returned an invalid Ghostex CLI path.".to_string())
}

fn parse_status_flag(line: Option<&str>) -> Result<bool, String> {
    match line {
        Some("0") => Ok(false),
        Some("1") => Ok(true),
        _ => Err("WSL returned an invalid Ghostex CLI status response.".to_string()),
    }
}

pub(in crate::windows_terminal_backend) fn resolve(
    preference: WindowsTerminalBackendPreference,
) -> Result<ResolvedWindowsTerminalBackend, String> {
    if preference == WindowsTerminalBackendPreference::PowerShell {
        return Ok(ResolvedWindowsTerminalBackend::PowerShell);
    }
    // A misset test home stops here with its own message instead of every WSL call failing later.
    wsl_test_home_environment()?;
    let requested_distribution = configured_wsl_distribution()?;
    let cached = state().lock().ok().and_then(|state| {
        (state.detection_complete && state.requested_distribution == requested_distribution)
            .then(|| state.distribution.clone())
    });
    let distribution = match cached {
        Some(distribution) => distribution,
        None => {
            let detected = match requested_distribution.as_deref() {
                    Some(requested) => resolve_initialized_wsl2_distribution(requested)?
                        .ok_or_else(|| {
                            format!(
                                "The configured WSL distribution '{requested}' is not an initialized WSL2 distribution. Update Windows Settings > Terminal > WSL Distribution using the exact name from `wsl.exe --list --verbose`."
                            )
                        })
                        .map(Some)?,
                    None => detect_initialized_wsl2_distribution()?,
                };
            if let Ok(mut state) = state().lock() {
                state.detection_complete = true;
                state.requested_distribution = requested_distribution.clone();
                state.distribution = detected.clone();
                if detected.is_none() {
                    state.auth_token = None;
                }
            }
            detected
        }
    };

    distribution
            .map(|distribution| ResolvedWindowsTerminalBackend::Wsl { distribution })
            .ok_or_else(|| {
                "Ghostex for Windows requires WSL2 and an initialized Linux distribution. Install and open a distribution once, or set Windows Settings > Terminal > WSL Distribution to its exact name; Ghostex will not run `wsl --install` automatically."
                    .to_string()
            })
}

pub(in crate::windows_terminal_backend) fn prepare_gxserver(
    preference: WindowsTerminalBackendPreference,
    progress: &mut dyn FnMut(WindowsWslSetupPhase),
) -> Result<ResolvedWindowsTerminalBackend, String> {
    progress(WindowsWslSetupPhase::Checking);
    super::native_package::record_app_dir();
    let backend = resolve(preference)?;
    let ResolvedWindowsTerminalBackend::Wsl { distribution } = &backend else {
        let force_full = package_update_required();
        super::native_package::refresh_existing(force_full)?;
        if force_full && let Ok(mut state) = state().lock() {
            state.package_update_required = false;
        }
        return Ok(backend);
    };
    let paths = resolve_wsl_ghostex_paths(distribution)?;
    if let Ok(mut state) = state().lock() {
        // A failed restart must never leave a previously read daemon token
        // available to a new sidebar bootstrap.
        state.auth_token = None;
    }

    let package = resolve_packaged_gxserver().ok_or_else(|| {
            "The Ghostex installer does not contain the WSL gxserver runtime for this Windows architecture. Reinstall this Ghostex build."
                .to_string()
        })?;
    let update_required = state()
        .lock()
        .map(|state| state.package_update_required)
        .unwrap_or(false);
    let gxserver_install_root = paths.data_path("gxserver");
    let gxserver_path = paths.data_path("gxserver/package/bin/gxserver");
    let package_identity_path = paths.data_path("gxserver/windows-app-runtime.sha256");
    let installed = run_wsl_status(
        distribution,
        &format!("test -x {}", posix_single_quote(&gxserver_path)),
    )?;
    // A timeout is not evidence that the installed package needs replacing.
    let installed_package_matches = if let Some(expected) = package.sha256.as_deref() {
        run_wsl_status(
            distribution,
            &format!(
                "test -r {file} && test \"$(cat {file})\" = {expected}",
                file = posix_single_quote(&package_identity_path),
                expected = posix_single_quote(expected),
            ),
        )?
    } else {
        true
    };
    if update_required || !installed || !installed_package_matches {
        if package.needs_download() {
            progress(WindowsWslSetupPhase::Downloading);
        }
        let archive_path = package.archive_path()?;
        progress(WindowsWslSetupPhase::Installing);
        install_packaged_gxserver(
            distribution,
            &gxserver_install_root,
            &archive_path,
            package.sha256.as_deref(),
        )?;
    }

    if let Ok(mut state) = state().lock() {
        state.package_update_required = false;
    }

    progress(WindowsWslSetupPhase::Starting);
    // gxserver reads its settings from the start (the GBots switch, telemetry, auto sleep), so the
    // copy goes in first. A failed copy leaves gxserver on the copy it had (settings_mirror.rs).
    if let Err(error) = mirror_settings_into(distribution) {
        log::warn!("WSL settings copy before gxserver start failed: {error}");
    }
    // CDXC:ServerDaemon 2026-10-18 WHY:
    // Discarding startup stderr hid health-probe timeouts behind a generic WSL failure, and the unavailable token then made Chat View look like an authentication problem.
    start_gxserver_with_first_key_handoff(
        distribution,
        &gxserver_path,
        &paths.state_path("gxserver/auth/first-key-handoff"),
    )
    .map_err(|error| {
        format!("gxserver could not start in WSL distribution '{distribution}': {error}")
    })?;
    progress(WindowsWslSetupPhase::Connecting);
    let token_file = paths.state_path("gxserver/auth/token");
    let token_output = run_wsl_capture_checked(
        distribution,
        &format!(
            "set -eu; token_file={}; test -f \"$token_file\"; cat \"$token_file\"",
            posix_single_quote(&token_file),
        ),
    )
    .map_err(|error| {
        format!("gxserver started in WSL, but its authentication token could not be read: {error}")
    })?;
    let token = validated_auth_token(&token_output).ok_or_else(|| {
        "gxserver started in WSL, but its authentication token is unavailable.".to_string()
    })?;
    let runtime_file = paths.state_path("gxserver/runtime/server.json");
    let gxserver_owner = spawn_gxserver_owner(distribution, &runtime_file)?;
    if let Ok(mut state) = state().lock() {
        state.distribution = Some(distribution.clone());
        state.auth_token = Some(token);
        if let Some(gxserver_owner) = gxserver_owner {
            state.gxserver_owner = Some(gxserver_owner);
        }
    }
    progress(WindowsWslSetupPhase::Ready);
    Ok(backend)
}

/// What the start script prints once gxserver answered: it took the one-time value, or the file
/// was still there (a gxserver that was already running) and the script deleted it.
const FIRST_KEY_TAKEN: &str = "first-key-taken";

/// Starts gxserver in `distribution` with `gxserver start`, handing it this app's one-time value for
/// its first owner key in `handoff` first, the way the macOS and Linux apps do
/// (`gpui_spawn_local_gxserver_daemon`).
///
/// CDXC:Security 2026-12-09 WHY:
/// GitHub #1488: the Windows app with the WSL backend started gxserver with `wsl.exe … gxserver
/// start` and never wrote `auth/first-key-handoff` (the app's own copy of that file is on the
/// Windows side, which the WSL gxserver never reads), so its first owner key was never taken and it
/// stayed on the token file, which gxserver can't tell from an agent's. Once a phone paired, the token
/// file no longer kept the door (CDXC:Security 2026-11-16 in server/src/security/policy.rs), so the
/// PC could approve no new device and its own "act as you" ask waited on the phone. The value goes in
/// through standard input (never argv or an environment a session inherits), the file is 0600, and a
/// file gxserver didn't take is deleted at once and this app forgets the value, as on macOS (review
/// round 3, R3-1). gxserver's rule is unchanged: the value still counts only while this computer has
/// no owner device.
/// SEE-ALSO: apps/desktop/src/app/owner_security/mod.rs (`keep_first_key_secret`, sent with the
/// first key), server/src/server/foreground.rs (reads and deletes the file at start).
fn start_gxserver_with_first_key_handoff(
    distribution: &str,
    gxserver_path: &str,
    handoff: &str,
) -> Result<(), String> {
    use std::io::Write as _;

    let secret = crate::app::owner_security::new_first_key_secret();
    let script = format!(
        r#"set -eu
gxserver={gxserver}
handoff={handoff}
test -x "$gxserver"
secret="$(cat)"
umask 077
if [ -n "$secret" ]; then
    mkdir -p "${{handoff%/*}}"
    rm -f "$handoff"
    (set -C; printf '%s' "$secret" > "$handoff")
fi
secret=
if ! "$gxserver" start --json >/dev/null; then
    rm -f "$handoff"
    exit 1
fi
if [ -e "$handoff" ]; then
    rm -f "$handoff"
else
    printf '%s\n' {taken}
fi"#,
        gxserver = posix_single_quote(gxserver_path),
        handoff = posix_single_quote(handoff),
        taken = FIRST_KEY_TAKEN,
    );
    let mut child = wsl_exec_command(distribution)?
        .args(["sh", "-lc", script.as_str()])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("Could not run wsl.exe: {error}"))?;
    // Closing standard input ends `cat`; an empty one starts gxserver without a value.
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(secret.as_deref().unwrap_or_default().as_bytes());
    }
    let output = child
        .wait_with_output()
        .map_err(|error| format!("wsl.exe did not finish: {error}"))?;
    if !output.status.success() {
        crate::app::owner_security::keep_first_key_secret(None);
        let stderr = decode_windows_command_output(&output.stderr);
        let detail = stderr.trim().chars().take(4096).collect::<String>();
        return Err(if detail.is_empty() {
            format!("wsl.exe {}", output.status)
        } else {
            format!("wsl.exe {}: {detail}", output.status)
        });
    }
    let taken = decode_windows_command_output(&output.stdout)
        .lines()
        .any(|line| line.trim() == FIRST_KEY_TAKEN);
    crate::app::owner_security::keep_first_key_secret(secret.filter(|_| taken));
    Ok(())
}

pub(in crate::windows_terminal_backend) fn terminal_invocation(
    command: Option<String>,
    working_directory: Option<&std::path::Path>,
) -> (String, Vec<String>) {
    match resolve(super::current_preference()) {
        Ok(ResolvedWindowsTerminalBackend::Wsl { distribution }) => {
            let mut args = match wsl_exec_args(&distribution) {
                Ok(args) => args,
                Err(message) => return wsl_error_invocation(&message),
            };
            let mut command = command.unwrap_or_else(|| {
                    "if [ -n \"${SHELL:-}\" ] && [ -x \"$SHELL\" ]; then exec \"$SHELL\" -l; elif [ -x /bin/bash ]; then exec /bin/bash -l; else exec /bin/sh -l; fi".to_string()
                });
            args.extend(["sh".to_string(), "-lc".to_string()]);
            if let Some(working_directory) = working_directory {
                /*
                Pass the Windows path as an argv value, never shell text.
                wslpath performs the drive/UNC translation inside the
                selected distribution before the requested command runs.
                Attach payloads already contain authoritative WSL paths
                from gxserver and therefore normally have no host cwd here.
                */
                command =
                    format!("wsl_cwd=$(wslpath -a -u \"$1\") && cd \"$wsl_cwd\" && {command}");
                args.push(command);
                args.push("ghostex-wsl".to_string());
                args.push(working_directory.to_string_lossy().into_owned());
            } else {
                args.push(command);
            }
            ("wsl.exe".to_string(), args)
        }
        Ok(ResolvedWindowsTerminalBackend::PowerShell) => {
            super::native::invocation(command, working_directory)
        }
        Err(message) => wsl_error_invocation(&message),
    }
}

/// A terminal that prints why the WSL terminal could not start, then exits.
fn wsl_error_invocation(message: &str) -> (String, Vec<String>) {
    (
        "wsl.exe".to_string(),
        vec![
            "--exec".to_string(),
            "sh".to_string(),
            "-lc".to_string(),
            format!("printf '%s\\n' {} >&2; exit 1", posix_single_quote(message)),
        ],
    )
}

pub(in crate::windows_terminal_backend) fn spawn_zmx_refresh(
    distribution: &str,
    session_name: &str,
    rows: u16,
    columns: u16,
) -> Result<std::process::Child, String> {
    let paths = resolve_wsl_ghostex_paths(distribution)?;
    let zmx_path = paths.data_path("gxserver/package/bin/zmx");
    let script = format!(
        "exec {} refresh-if-stale {} {} {}",
        posix_single_quote(&zmx_path),
        posix_single_quote(session_name),
        rows,
        columns,
    );
    wsl_exec_command(distribution)?
        .args(["sh", "-lc", script.as_str()])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "Could not request a WSL zmx viewport refresh.".to_string())
}

pub(in crate::windows_terminal_backend) fn resource_process_snapshot() -> Option<String> {
    let ResolvedWindowsTerminalBackend::Wsl { distribution } =
        resolve(super::current_preference()).ok()?
    else {
        return None;
    };
    run_wsl_capture(
        &distribution,
        "exec /bin/ps -axo pid=,ppid=,pcpu=,rss=,command=",
    )
}

pub(in crate::windows_terminal_backend) fn resource_server_snapshot() -> Option<String> {
    let ResolvedWindowsTerminalBackend::Wsl { distribution } =
        resolve(super::current_preference()).ok()?
    else {
        return None;
    };
    run_wsl_capture(
        &distribution,
        "test -x /usr/bin/lsof && exec /usr/bin/lsof -nP -iTCP -sTCP:LISTEN -F pcn",
    )
}

pub(in crate::windows_terminal_backend) fn resource_process_cwd_snapshot(
    pids: &[u32],
) -> Option<String> {
    if pids.is_empty() {
        return None;
    }
    let ResolvedWindowsTerminalBackend::Wsl { distribution } =
        resolve(super::current_preference()).ok()?
    else {
        return None;
    };
    let pid_list = pids
        .iter()
        .map(u32::to_string)
        .collect::<Vec<_>>()
        .join(",");
    run_wsl_capture(
        &distribution,
        &format!("test -x /usr/bin/lsof && exec /usr/bin/lsof -nP -a -d cwd -p {pid_list} -F pn"),
    )
}

pub(in crate::windows_terminal_backend) fn source_code_server_command(
    project_path: &Path,
    required_node_major: u64,
    bind_address: &str,
    link_vscode_user_config: bool,
    use_vscode_insiders_user_config: bool,
    owned_node_entry: &str,
) -> Result<Command, String> {
    let ResolvedWindowsTerminalBackend::Wsl { distribution } =
        resolve(super::current_preference())?
    else {
        return Err("This feature requires the WSL environment. Native PowerShell supports Windows agents and project terminals.".into());
    };
    ensure_source_runtime_installed(&distribution)?;
    let wsl_project_path = source_runtime_wsl_path(project_path)?;
    let paths = resolve_wsl_ghostex_paths(&distribution)?;
    let repo_root = paths.data_path("source-runtime/package");
    let storage_root = paths.data_path("code-server-runtime-gpui");
    let script = r#"set -eu
repo_root="$1"
storage_root="$2"
project_path="$3"
required_node_major="$4"
bind_address="$5"
link_vscode_user_config="$6"
use_vscode_insiders_user_config="$7"
owned_node_entry="$8"

test -f "$repo_root/out/node/entry.js"
test -d "$project_path"

test -x "$repo_root/lib/node"
node="$repo_root/lib/node"
# The sealed WSL payload's bundled `lib/node` was already validated on install; avoid spawning an
# extra Node process just to print its major version on every launch.
: "$required_node_major"

unset VSCODE_IPC_HOOK_CLI
unset CODE_SERVER_PARENT_PID
unset VSCODE_DEV
export NODE_ENV=production
user_data_dir="$storage_root/user-data"
extensions_dir="$storage_root/extensions"
mkdir -p "$user_data_dir" "$extensions_dir"

set -- "$node" --eval "$owned_node_entry" -- "$repo_root/out/node/entry.js"
if [ "$use_vscode_insiders_user_config" = "1" ]; then
    vscode_user_config_dir="$HOME/.config/Code - Insiders/User"
else
    vscode_user_config_dir="$HOME/.config/Code/User"
fi
if [ "$link_vscode_user_config" = "1" ]; then
    set -- "$@" --link-vscode-user-config --vscode-user-config-dir "$vscode_user_config_dir"
fi
cd "$project_path"
exec "$@" \
    --auth none \
    --bind-addr "$bind_address" \
    --disable-telemetry \
    --disable-update-check \
    --disable-workspace-trust \
    --disable-getting-started-override \
    --ignore-last-opened \
    --app-name "ghostex Code" \
    --user-data-dir "$user_data_dir" \
    --extensions-dir "$extensions_dir"
"#;
    let required_node_major = required_node_major.to_string();
    let mut command = wsl_exec_command(&distribution)?;
    command.args([
        "sh",
        "-lc",
        script,
        "ghostex-source",
        repo_root.as_str(),
        storage_root.as_str(),
        wsl_project_path.as_str(),
        required_node_major.as_str(),
        bind_address,
        if link_vscode_user_config { "1" } else { "0" },
        if use_vscode_insiders_user_config {
            "1"
        } else {
            "0"
        },
        owned_node_entry,
    ]);
    Ok(command)
}

/// Stops the code-server holding `port` inside WSL when it is one Ghostex started (its
/// `--user-data-dir` is the folder `source_code_server_command` gives it); true when it stopped one.
///
/// CDXC:CodeEditor 2026-10-16 DECISION:
/// User: "Yes, stop it automatically". A VS Code that an older build (10.22, 10.23) left running inside WSL keeps the editor port after its Windows `wsl.exe` is gone, and every Source open then failed until `wsl --shutdown` (issue #232). Ghostex stops that leftover and launches its own; a process on the port that does not use Ghostex's editor folder is never touched and still ends the launch with the port-in-use error. One `wsl.exe` call, made only when the port is busy.
pub(in crate::windows_terminal_backend) fn stop_leftover_source_code_server(
    port: u16,
) -> Result<bool, String> {
    let ResolvedWindowsTerminalBackend::Wsl { distribution } =
        resolve(super::current_preference())?
    else {
        return Ok(false);
    };
    let owners_scan = wsl_port_owners_script(port);
    let script = format!(
        r#"set -eu
{WSL_STORAGE_DIRS_SCRIPT}
user_data_dir="${{ghostex_data_dir%/}}/code-server-runtime-gpui/user-data"
{owners_scan}
if [ -z "$owners" ]; then
    echo none
    exit 0
fi
uses_ghostex_editor_folder() {{
    tr '\0' '\n' <"/proc/$1/cmdline" 2>/dev/null |
        awk -v dir="$user_data_dir" 'previous == "--user-data-dir" && $0 == dir {{ found = 1 }} {{ previous = $0 }} END {{ exit !found }}'
}}
# code-server's listening process is a fork without arguments; its parent carries them.
targets=""
for pid in $owners; do
    parent="$(sed 's/.*) //' "/proc/$pid/stat" 2>/dev/null | cut -d' ' -f2)"
    if uses_ghostex_editor_folder "$pid"; then
        targets="$targets $pid"
    elif [ -n "$parent" ] && uses_ghostex_editor_folder "$parent"; then
        targets="$targets $pid $parent"
    else
        echo foreign
        exit 0
    fi
done
kill -TERM $targets 2>/dev/null || true
waited=0
while [ "$waited" -lt 50 ]; do
    alive=""
    for pid in $targets; do
        if kill -0 "$pid" 2>/dev/null; then alive="$alive $pid"; fi
    done
    if [ -z "$alive" ]; then
        echo stopped
        exit 0
    fi
    sleep 0.1
    waited=$((waited + 1))
done
kill -KILL $alive 2>/dev/null || true
echo stopped
"#
    );
    let output = run_wsl_capture(&distribution, &script)
        .ok_or_else(|| "Could not inspect the Code editor port inside WSL.".to_string())?;
    Ok(output.trim() == "stopped")
}

/// For Stop in Dev servers: a line for each of `pids` that still runs, with its pid, `own` or
/// `other` for whose it is, and its start, which tells it from a later process with that pid.
pub(in crate::windows_terminal_backend) fn dev_server_process_facts(
    pids: &[u32],
) -> Option<String> {
    if pids.is_empty() {
        return None;
    }
    let ResolvedWindowsTerminalBackend::Wsl { distribution } =
        resolve(super::current_preference()).ok()?
    else {
        return None;
    };
    let pids = pid_words(pids);
    run_wsl_capture(
        &distribution,
        &format!(
            r#"me="$(id -u)"
for pid in {pids}; do
    stat="$(sed 's/.*) //' "/proc/$pid/stat" 2>/dev/null)" || continue
    case "$stat" in ""|Z*|X*) continue ;; esac
    whose=other
    if [ "$(stat -c %u "/proc/$pid" 2>/dev/null)" = "$me" ]; then whose=own; fi
    printf '%s %s %s\n' "$pid" "$whose" "$(printf '%s' "$stat" | cut -d' ' -f20)"
done
"#
        ),
    )
}

/// Asks `pids` inside WSL to close, or ends them (`force`). False when WSL would not let it.
pub(in crate::windows_terminal_backend) fn signal_dev_server(pids: &[u32], force: bool) -> bool {
    let Ok(ResolvedWindowsTerminalBackend::Wsl { distribution }) =
        resolve(super::current_preference())
    else {
        return false;
    };
    let signal = if force { "KILL" } else { "TERM" };
    let pids = pid_words(pids);
    let script = format!(
        r#"for pid in {pids}; do
    kill -{signal} "$pid" 2>/dev/null || [ ! -d "/proc/$pid" ] || {{ echo denied; exit 0; }}
done
echo sent
"#
    );
    run_wsl_capture(&distribution, &script).is_some_and(|output| output.trim() == "sent")
}

fn pid_words(pids: &[u32]) -> String {
    pids.iter()
        .map(u32::to_string)
        .collect::<Vec<_>>()
        .join(" ")
}

/// Sets `owners` to the pids of the WSL processes listening on `port`, read from `/proc` so it
/// needs neither lsof nor ss.
fn wsl_port_owners_script(port: u16) -> String {
    format!(
        r#"port_hex="$(printf '%04X' {port})"
inodes="$(awk -v suffix=":$port_hex" 'FNR > 1 && $4 == "0A" && substr($2, length($2) - 4) == suffix {{ print $10 }}' /proc/net/tcp /proc/net/tcp6 2>/dev/null || true)"
owners=""
if [ -n "$inodes" ]; then
    for fd in /proc/[0-9]*/fd/*; do
        target="$(readlink "$fd" 2>/dev/null)" || continue
        for inode in $inodes; do
            if [ "$target" = "socket:[$inode]" ]; then
                pid="${{fd#/proc/}}"
                pid="${{pid%%/*}}"
                case " $owners " in *" $pid "*) ;; *) owners="$owners $pid" ;; esac
            fi
        done
    done
fi"#
    )
}

/// The WSL processes listening on `port`, as (pid, program name).
pub(in crate::windows_terminal_backend) fn source_code_server_port_owners(
    port: u16,
) -> Result<Vec<(u32, String)>, String> {
    let ResolvedWindowsTerminalBackend::Wsl { distribution } =
        resolve(super::current_preference())?
    else {
        return Ok(Vec::new());
    };
    let owners_scan = wsl_port_owners_script(port);
    let script = format!(
        r#"set -eu
{owners_scan}
for pid in $owners; do
    printf '%s %s\n' "$pid" "$(cat "/proc/$pid/comm" 2>/dev/null || echo unknown)"
done
"#
    );
    let output = run_wsl_capture(&distribution, &script)
        .ok_or_else(|| "Could not inspect the Code editor port inside WSL.".to_string())?;
    Ok(output
        .lines()
        .filter_map(|line| {
            let (pid, name) = line.trim().split_once(' ')?;
            Some((pid.parse().ok()?, name.to_string()))
        })
        .collect())
}

/// Ends every WSL process listening on `port` (the Code view's "Close it and retry"): true when
/// one was ended, false when none listens, and an error when WSL would not let them be ended.
pub(in crate::windows_terminal_backend) fn end_source_code_server_port_owners(
    port: u16,
) -> Result<bool, String> {
    let ResolvedWindowsTerminalBackend::Wsl { distribution } =
        resolve(super::current_preference())?
    else {
        return Ok(false);
    };
    let owners_scan = wsl_port_owners_script(port);
    let script = format!(
        r#"set -eu
{owners_scan}
if [ -z "$owners" ]; then
    echo none
    exit 0
fi
kill -TERM $owners 2>/dev/null || true
waited=0
while [ "$waited" -lt 30 ]; do
    alive=""
    for pid in $owners; do
        if [ -d "/proc/$pid" ]; then alive="$alive $pid"; fi
    done
    if [ -z "$alive" ]; then
        echo ended
        exit 0
    fi
    sleep 0.1
    waited=$((waited + 1))
done
kill -KILL $alive 2>/dev/null || true
sleep 0.2
for pid in $alive; do
    if [ -d "/proc/$pid" ]; then
        echo denied
        exit 0
    fi
done
echo ended
"#
    );
    let output = run_wsl_capture(&distribution, &script)
        .ok_or_else(|| "Could not reach WSL to close the program.".to_string())?;
    match output.trim() {
        "ended" => Ok(true),
        "none" => Ok(false),
        _ => Err("It runs as another user in WSL, so Ghostex can’t close it.".to_string()),
    }
}

pub(in crate::windows_terminal_backend) fn source_code_server_open_file_command(
    file_path: &Path,
    line: Option<u32>,
    column: Option<u32>,
    workspace_folder: &Path,
    required_node_major: u64,
) -> Result<Command, String> {
    let ResolvedWindowsTerminalBackend::Wsl { distribution } =
        resolve(super::current_preference())?
    else {
        return Err("This feature requires the WSL environment. Native PowerShell supports Windows agents and project terminals.".into());
    };
    let wsl_file_path = source_runtime_wsl_path(file_path)?;
    let wsl_workspace_folder = source_runtime_wsl_path(workspace_folder)?;
    let paths = resolve_wsl_ghostex_paths(&distribution)?;
    let repo_root = paths.data_path("source-runtime/package");
    let user_data_dir = paths.data_path("code-server-runtime-gpui/user-data");
    let script = r#"set -eu
repo_root="$1"
user_data_dir="$2"
file_path="$3"
required_node_major="$4"
line="$5"
column="$6"
workspace_folder="$7"
node="$repo_root/lib/node"
test -x "$node"
test -f "$repo_root/out/node/entry.js"
node_major="$("$node" -p 'process.versions.node.split(".")[0]')"
test "$node_major" = "$required_node_major"
unset VSCODE_IPC_HOOK_CLI
unset CODE_SERVER_PARENT_PID
unset VSCODE_DEV
export NODE_ENV=production
session_socket="$user_data_dir/code-server-ipc.sock"
cd "$(dirname "$file_path")"
if [ "$line" -gt 0 ]; then
    target="$file_path:$line"
    if [ "$column" -gt 0 ]; then
        target="$target:$column"
    fi
    set -- --goto "$target"
else
    set -- "$file_path"
fi
exec "$node" "$repo_root/out/node/entry.js" \
    --user-data-dir "$user_data_dir" \
    --session-socket "$session_socket" \
    --reuse-window \
    --queue-open \
    --open-request-key ghostex-source-file-open \
    --open-workspace-folder "$workspace_folder" \
    "$@"
"#;
    let required_node_major = required_node_major.to_string();
    let line = line.unwrap_or(0).to_string();
    let column = column.unwrap_or(0).to_string();
    let mut command = wsl_exec_command(&distribution)?;
    command.args([
        "sh",
        "-lc",
        script,
        "ghostex-source-open-file",
        repo_root.as_str(),
        user_data_dir.as_str(),
        wsl_file_path.as_str(),
        required_node_major.as_str(),
        line.as_str(),
        column.as_str(),
        wsl_workspace_folder.as_str(),
    ]);
    Ok(command)
}
