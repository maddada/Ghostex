//! A test copy's own Ghostex folder inside WSL (`GHOSTEX_WSL_HOME`), handed to every `wsl.exe`
//! call that runs in the selected distribution.

use std::process::Command;

use super::*;

const WSL_HOME_VARIABLE: &str = "GHOSTEX_WSL_HOME";
const PORT_VARIABLE: &str = "GHOSTEX_GXSERVER_DEV_PORT";
/// The ports a test gxserver may use, the same range `cargo xtask test-server` draws from; none of
/// the real gxserver's (58744 inside WSL, 58745 for its remote listener, 58746 for the native
/// Windows one, which WSL2's localhost forwarding shares) is in it.
const TEST_GXSERVER_PORTS: std::ops::RangeInclusive<u16> = 58900..=58999;
/// The folder prefix every test home starts with (`/tmp/gxts-<name>`, as `cargo xtask test-server`).
const TEST_WSL_HOME_PREFIX: &str = "/tmp/gxts-";
/// zmx binds `<home>/zmx/<session>` and Linux caps a socket path at 107 bytes; session names run
/// to about 20 bytes, so a longer home could not hold its own sessions.
const MAX_WSL_HOME_LENGTH: usize = 80;
/// A session bus address that reaches no bus (`NO_SESSION_BUS` in tooling/xtask/src/test_server.rs).
const NO_SESSION_BUS: &str = "unix:path=/nonexistent/ghostex-test-home-has-no-session-bus";

/// CDXC:PlatformSupport 2026-11-29 WHY:
/// A Windows test copy started with its own `GHOSTEX_HOME` still used the user's real WSL Ghostex folders: every WSL script runs through `wsl.exe`, which does not forward `GHOSTEX_HOME`, so the copy wrote the real `~/.config/ghostex/native-sidebar-settings.json` and installed, started and used the real WSL gxserver in `~/.local/share/ghostex/gxserver/` (blocked the Windows test of PR #841). Forwarding the Windows `GHOSTEX_HOME` with WSLENV `/p` gives a `/mnt/c` path, where WSL2 cannot reliably make gxserver's Unix sockets, so a test copy names a Linux folder of its own (`/tmp/gxts-<name>`) in `GHOSTEX_WSL_HOME`. Every `wsl.exe` call into the distribution then runs under `env GHOSTEX_HOME=<it> ZMX_DIR=<it>/zmx GHOSTEX_GXSERVER_DEV_PORT=<port>`: the settings copy, the path resolution, the gxserver install and start, the CLI, terminals and zmx refreshes. ZMX_DIR inside the home keeps the copy's zmx sessions apart and makes them its own (`zmx_socket_directory_is_shared` in server/src/zmx/screen_capture.rs); gxserver itself keeps a separate profile's server id off the real server's and off live sockets (server/src/identity.rs). The folder must start with `/tmp/gxts-` and the port must be set in the test range 58900-58999 (the one `cargo xtask test-server` draws from): a second gxserver on a real port such as 58744 would find the real one there instead of starting its own, and a typo must not point the copy at a real folder. A bad value refuses the call instead of falling back to the real folders. Unset, nothing changes.
/// The home is also HOME, with the XDG folders inside it and a session bus address that reaches no bus, as a test server's own HOME (user rule 2026-11-27: test copies and test servers never touch the user's real agent logins or home files). Without it, the first proof run's model-picker check ran the real `~/.local/bin/claude` on the real login and added a `/tmp/gxts-…/cache/model-picker-scratch` project to the real `~/.claude.json`. HOME is the Ghostex home itself, not a folder inside it, because a separate profile's gxserver installs agent skills and config there (`agent_config_home_dir` in server/src/paths.rs), so its agents find them. Agents there have no login and nothing from the real `~/.local/bin` on PATH.
/// SEE-ALSO: tooling/xtask/src/test_server.rs (the same isolation for a test gxserver on macOS and Linux), ai/testing.md "Throwaway gxserver".
pub(super) fn wsl_test_home_environment() -> Result<Vec<String>, String> {
    let Some(home) = std::env::var(WSL_HOME_VARIABLE)
        .ok()
        .map(|value| value.trim().trim_end_matches('/').to_string())
        .filter(|value| !value.is_empty())
    else {
        return Ok(Vec::new());
    };
    if !home.starts_with(TEST_WSL_HOME_PREFIX)
        || home.len() > MAX_WSL_HOME_LENGTH
        || home.chars().any(char::is_control)
    {
        return Err(format!(
            "{WSL_HOME_VARIABLE} must be a Linux folder starting with {TEST_WSL_HOME_PREFIX} of at most {MAX_WSL_HOME_LENGTH} characters, such as /tmp/gxts-<name>."
        ));
    }
    let port = std::env::var(PORT_VARIABLE)
        .ok()
        .and_then(|value| value.trim().parse::<u16>().ok())
        .filter(|port| TEST_GXSERVER_PORTS.contains(port))
        .ok_or_else(|| {
            format!(
                "{WSL_HOME_VARIABLE} needs {PORT_VARIABLE} set to a free port in 58900-58999, so its WSL gxserver does not meet the real one."
            )
        })?;
    Ok(vec![
        "/usr/bin/env".to_string(),
        format!("GHOSTEX_HOME={home}"),
        format!(
            "{}={}",
            ghostex_owner_keys::STORE_VARIABLE,
            ghostex_owner_keys::FILE_STORE
        ),
        format!("ZMX_DIR={home}/zmx"),
        format!("{PORT_VARIABLE}={port}"),
        format!("HOME={home}"),
        format!("XDG_CONFIG_HOME={home}/.config"),
        format!("XDG_DATA_HOME={home}/.local/share"),
        format!("XDG_STATE_HOME={home}/.local/state"),
        format!("XDG_CACHE_HOME={home}/.cache"),
        format!("DBUS_SESSION_BUS_ADDRESS={NO_SESSION_BUS}"),
    ])
}

/// The arguments that run a program inside `distribution`: `--distribution <d> --exec`, then the
/// test home's `env` prefix when `GHOSTEX_WSL_HOME` is set. The program and its arguments follow.
pub(super) fn wsl_exec_args(distribution: &str) -> Result<Vec<String>, String> {
    let mut args = vec![
        "--distribution".to_string(),
        distribution.to_string(),
        "--exec".to_string(),
    ];
    args.extend(wsl_test_home_environment()?);
    Ok(args)
}

/// A hidden `wsl.exe` command that runs a program inside `distribution` (`wsl_exec_args`).
pub(super) fn wsl_exec_command(distribution: &str) -> Result<Command, String> {
    let mut command = hidden_command(&wsl_program());
    command.args(wsl_exec_args(distribution)?);
    Ok(command)
}

/// The full path of `wsl.exe`, which a program that keeps running needs
/// (packages/paths/src/lasting_program.rs): where Windows looks first, then the PATH.
fn wsl_program() -> String {
    let system = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::iter::once(std::path::PathBuf::from(system).join("System32"))
        .chain(std::env::split_paths(&path))
        .map(|folder| folder.join("wsl.exe"))
        .find(|program| program.is_file())
        .map_or_else(
            || "wsl.exe".to_string(),
            |program| program.to_string_lossy().into_owned(),
        )
}
