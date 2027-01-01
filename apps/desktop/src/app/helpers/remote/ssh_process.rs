// C1 wave-1 deferred split: apps/desktop/src/app/helpers/remote.rs (~8.2k
// lines) further divided into responsibility-scoped submodules (pure move,
// no logic changes). This file holds the SSH askpass script (its broker is in
// askpass_broker.rs since 2026-11-26), keychain
// password read, and macOS remote-process spawn/terminate helpers. See
// docs/2026-08-22/repo-restructure/SPLITS.md C1.

use std::{
    collections::HashMap,
    env, fs,
    io::Read,
    path::Path,
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use ghostex_paths::lasting_program::{LastingChild, LastingProgram, Stream};

use crate::app::helpers::*;
use crate::*;

pub(crate) const TEMP_REMOTE_LOCAL_READY_TITLE: &str = "TEMP_REMOTE_LOCAL_READY_20260814";
pub(crate) const TEMP_REMOTE_SSH_READY_TITLE: &str = "TEMP_REMOTE_SSH_READY_20260814";

pub(crate) fn gpui_remote_ssh_executable() -> String {
    #[cfg(windows)]
    {
        gpui_windows_system_executable("OpenSSH/ssh.exe")
    }
    #[cfg(not(windows))]
    {
        "/usr/bin/ssh".to_string()
    }
}

pub(crate) fn gpui_remote_tar_executable() -> String {
    #[cfg(windows)]
    {
        gpui_windows_system_executable("tar.exe")
    }
    #[cfg(not(windows))]
    {
        "/usr/bin/tar".to_string()
    }
}

/// CDXC:PlatformSupport 2026-12-22 WHY:
/// On Windows a process keeps its working folder open, and Windows renames no folder with something open inside it. Tunnels that inherited `Ghostex\current` from an app started there and then outlived it made Setup fail with "Access is denied" (13.8.0 to 14.0.0, 22 Dec). The launcher starts the app in the user's home (src/bin/ghostex_gpui_cef_bootstrap.rs), but the app can also be started without it, so these processes name that folder themselves.
/// SEE-ALSO: src/windows_installer_processes.rs (Setup stopping the ones older versions leave).
pub(crate) fn gpui_remote_background_command(executable: &str) -> Command {
    #[allow(unused_mut)]
    let mut command = gpui_background_command(executable);
    #[cfg(windows)]
    if let Some(folder) = ["USERPROFILE", "SystemRoot"]
        .into_iter()
        .filter_map(env::var_os)
        .map(std::path::PathBuf::from)
        .find(|folder| folder.is_dir())
    {
        command.current_dir(folder);
    }
    command
}

/// Starts an ssh this app keeps open: a tunnel. `stderr` is piped only for one that is read for the tunnel's whole life.
/// SEE-ALSO: packages/paths/src/lasting_program.rs (why it gets nothing else this app has open).
pub(crate) fn gpui_spawn_remote_tunnel(
    command: &mut Command,
    stderr: Stream,
) -> std::io::Result<LastingChild> {
    gpui_spawn_lasting_ssh(
        command,
        LastingProgram {
            stdin: Stream::Nowhere,
            stdout: Stream::Nowhere,
            stderr,
            own_ctrl_c_group: false,
        },
    )
}

/// The same for an ssh whose other streams are used too: the remote code editor's.
pub(crate) fn gpui_spawn_lasting_ssh(
    command: &mut Command,
    program: LastingProgram,
) -> std::io::Result<LastingChild> {
    let child = program.spawn(command)?;
    #[cfg(windows)]
    ghostex_paths::tailcat_forward::end_with_this_process(&child);
    Ok(child)
}

/// Starts an ssh this app owns. Windows does not end a child with its parent, so there it joins the job that ends it with this app however the app ends (`end_with_this_process`); on macOS and Linux the next launch stops leftovers (tunnel_registry.rs).
pub(crate) fn gpui_spawn_remote_process(command: &mut Command) -> std::io::Result<Child> {
    let child = command.spawn()?;
    #[cfg(windows)]
    ghostex_paths::tailcat_forward::end_with_this_process(&child);
    Ok(child)
}

pub(crate) fn gpui_remote_ssh_terminal_environment(
    askpass: Option<&GpuiRemoteAskpassScript>,
) -> Vec<(String, String)> {
    let environment: Vec<_> = gpui_remote_ssh_askpass_environment(askpass)
        .unwrap_or_default()
        .into_iter()
        .filter(|(key, _)| {
            matches!(
                key.as_str(),
                "DISPLAY"
                    | "SSH_ASKPASS"
                    | "SSH_ASKPASS_REQUIRE"
                    | "GHOSTEX_REMOTE_SSH_ASKPASS_MACHINE"
            )
        })
        .collect();
    #[cfg(windows)]
    let mut environment = environment;
    #[cfg(windows)]
    environment.push((
        "GHOSTEX_REMOTE_SSH_CLIENT".to_string(),
        "windows".to_string(),
    ));
    environment
}

#[cfg(target_os = "macos")]
pub(crate) fn gpui_read_remote_ssh_password_from_keychain(
    remote_machine_id: &str,
) -> Result<Vec<u8>, String> {
    const PASSWORD_CAPACITY: usize = 4_096;
    let remote_machine_id = std::ffi::CString::new(remote_machine_id)
        .map_err(|_| "Could not read the saved SSH password from Keychain.".to_string())?;
    let mut password = vec![0_u8; PASSWORD_CAPACITY];
    let mut password_length = 0_usize;
    let result = unsafe {
        GhostexGpuiCopyRemoteSshPassword(
            remote_machine_id.as_ptr(),
            password.as_mut_ptr(),
            password.len(),
            &mut password_length,
        )
    };
    if result == -1 {
        return Err("The saved SSH password is no longer available in Keychain.".to_string());
    }
    if result != 1 || password_length == 0 || password_length > password.len() {
        password.fill(0);
        return Err("Could not read the saved SSH password from Keychain.".to_string());
    }
    password.truncate(password_length);
    Ok(password)
}

/// The saved password reaches ssh's askpass helper through a named pipe in a private (0700)
/// folder: the helper reads the answer from it with `/bin/cat` (the shell's own `read` where there
/// is no `/bin/cat`, as on NixOS), and this app's broker
/// thread answers each read with the password from the system keyring (askpass_broker.rs).
/// `serve` says how long: terminals until they close, tunnels and one-shot commands only while
/// their ssh signs in.
///
/// CDXC:RemoteMachines 2026-11-14 WHY: The helper used to read a Unix socket with `nc -U`, which
/// Linux distributions don't install by default (Arch/Omarchy has no `nc` at all), so a computer
/// added through Easy Connect, which signs in with its saved SSH password, failed with "requires
/// netcat-openbsd" until the user installed it by hand. A pipe needs only the shell, on macOS and
/// on every Linux (`/bin/cat` where it exists, which NixOS lacks), with the same access rule (only
/// this user can open the folder) and nothing written to disk. Don't bring back a helper that
/// needs a program the system may lack.
#[cfg(any(target_os = "macos", target_os = "linux"))]
pub(crate) fn gpui_remote_ssh_askpass_script(
    config: &GpuiRemoteMachineConfig,
    serve: GpuiAskpassServe,
) -> Result<Option<GpuiRemoteAskpassScript>, String> {
    if !config.has_saved_password {
        return Ok(None);
    }
    let failed = || "Could not prepare SSH password helper.".to_string();
    let base = gpui_askpass_base_directory()
        .ok_or_else(|| GPUI_ASKPASS_NO_EXEC_FOLDER_TEXT.to_string())?;
    let folder = GpuiAskpassFolder::create(&base).map_err(|_| failed())?;
    let remote_machine_id = config.remote_machine_id.clone();
    let mut askpass = GpuiRemoteAskpassScript {
        broker: None,
        directory: folder.directory,
        script: folder.script,
    };
    // From here a failure drops `askpass`, which removes the folder.
    askpass.broker = Some(
        GpuiAskpassBroker::start(
            folder.pipe,
            serve,
            GPUI_ASKPASS_HANDSHAKE_WINDOW,
            Box::new(move || {
                gpui_read_remote_ssh_password_from_keychain(remote_machine_id.as_str()).ok()
            }),
        )
        .map_err(|_| failed())?,
    );
    Ok(Some(askpass))
}

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
pub(crate) fn gpui_remote_ssh_askpass_environment(
    askpass: Option<&GpuiRemoteAskpassScript>,
) -> Option<HashMap<String, String>> {
    let askpass = askpass?;
    let mut environment: HashMap<String, String> = env::vars().collect();
    environment
        .entry("DISPLAY".to_string())
        .or_insert_with(|| "localhost:0".to_string());
    environment.insert(
        "SSH_ASKPASS".to_string(),
        gpui_path_string(askpass.script.as_path()),
    );
    environment.insert("SSH_ASKPASS_REQUIRE".to_string(), "force".to_string());
    #[cfg(windows)]
    environment.insert(
        "GHOSTEX_REMOTE_SSH_ASKPASS_MACHINE".to_string(),
        askpass.remote_machine_id.clone(),
    );
    Some(environment)
}

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
pub(crate) fn gpui_run_remote_process(
    executable: &str,
    arguments: &[String],
    environment: Option<HashMap<String, String>>,
    timeout: Duration,
) -> GpuiRemoteProcessResult {
    if !gpui_remote_process_launch_input_is_safe(executable, arguments, environment.as_ref()) {
        return GpuiRemoteProcessResult {
            exit_code: 126,
            stderr: "Remote gxserver process launch input was invalid.".to_string(),
            stdout: String::new(),
        };
    }
    let mut command = gpui_remote_background_command(executable);
    command
        .args(arguments)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(environment) = environment {
        command.env_clear();
        command.envs(environment);
    }
    let mut child = match gpui_spawn_remote_process(&mut command) {
        Ok(child) => child,
        Err(error) => {
            return GpuiRemoteProcessResult {
                exit_code: 127,
                stderr: error.to_string(),
                stdout: String::new(),
            };
        }
    };
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                #[cfg(unix)]
                use std::os::unix::process::ExitStatusExt as _;

                let mut stdout = String::new();
                let mut stderr = String::new();
                if let Some(mut pipe) = child.stdout.take() {
                    let _ = pipe.read_to_string(&mut stdout);
                }
                if let Some(mut pipe) = child.stderr.take() {
                    let _ = pipe.read_to_string(&mut stderr);
                }
                return GpuiRemoteProcessResult {
                    exit_code: {
                        #[cfg(unix)]
                        {
                            status.code().or_else(|| status.signal()).unwrap_or(1)
                        }
                        #[cfg(windows)]
                        {
                            status.code().unwrap_or(1)
                        }
                    },
                    stderr,
                    stdout,
                };
            }
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(50)),
            _ => {
                gpui_terminate_remote_process(&mut child);
                return GpuiRemoteProcessResult {
                    exit_code: 124,
                    stderr: "Remote SSH command timed out.".to_string(),
                    stdout: String::new(),
                };
            }
        }
    }
}

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
pub(crate) fn gpui_run_remote_process_with_stdin_file(
    executable: &str,
    arguments: &[String],
    environment: Option<HashMap<String, String>>,
    stdin_path: &Path,
    timeout: Duration,
) -> GpuiRemoteProcessResult {
    if !gpui_remote_process_launch_input_is_safe(executable, arguments, environment.as_ref()) {
        return GpuiRemoteProcessResult {
            exit_code: 126,
            stderr: "Remote gxserver process launch input was invalid.".to_string(),
            stdout: String::new(),
        };
    }
    let input = match fs::File::open(stdin_path) {
        Ok(input) => input,
        Err(_) => {
            return GpuiRemoteProcessResult {
                exit_code: 126,
                stderr: "Could not read the gxserver package for upload.".to_string(),
                stdout: String::new(),
            };
        }
    };
    gpui_run_remote_process_with_stdin_reader(executable, arguments, environment, input, timeout)
}

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
pub(crate) fn gpui_run_remote_process_with_stdin_bytes(
    executable: &str,
    arguments: &[String],
    environment: Option<HashMap<String, String>>,
    input: Vec<u8>,
    timeout: Duration,
) -> GpuiRemoteProcessResult {
    gpui_run_remote_process_with_stdin_reader(
        executable,
        arguments,
        environment,
        std::io::Cursor::new(input),
        timeout,
    )
}

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
fn gpui_run_remote_process_with_stdin_reader(
    executable: &str,
    arguments: &[String],
    environment: Option<HashMap<String, String>>,
    input: impl Read + Send + 'static,
    timeout: Duration,
) -> GpuiRemoteProcessResult {
    if !gpui_remote_process_launch_input_is_safe(executable, arguments, environment.as_ref()) {
        return GpuiRemoteProcessResult {
            exit_code: 126,
            stderr: "Remote gxserver process launch input was invalid.".to_string(),
            stdout: String::new(),
        };
    }
    let mut command = gpui_remote_background_command(executable);
    command
        .args(arguments)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(environment) = environment {
        command.env_clear();
        command.envs(environment);
    }
    let mut child = match gpui_spawn_remote_process(&mut command) {
        Ok(child) => child,
        Err(error) => {
            return GpuiRemoteProcessResult {
                exit_code: 127,
                stderr: error.to_string(),
                stdout: String::new(),
            };
        }
    };
    let Some(mut child_stdin) = child.stdin.take() else {
        gpui_terminate_remote_process(&mut child);
        return GpuiRemoteProcessResult {
            exit_code: 126,
            stderr: "Could not open the SSH input stream.".to_string(),
            stdout: String::new(),
        };
    };
    let writer = thread::spawn(move || {
        let mut input = input;
        let _ = std::io::copy(&mut input, &mut child_stdin);
    });
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                #[cfg(unix)]
                use std::os::unix::process::ExitStatusExt as _;

                let _ = writer.join();
                let mut stdout = String::new();
                let mut stderr = String::new();
                if let Some(mut pipe) = child.stdout.take() {
                    let _ = pipe.read_to_string(&mut stdout);
                }
                if let Some(mut pipe) = child.stderr.take() {
                    let _ = pipe.read_to_string(&mut stderr);
                }
                return GpuiRemoteProcessResult {
                    exit_code: {
                        #[cfg(unix)]
                        {
                            status.code().or_else(|| status.signal()).unwrap_or(1)
                        }
                        #[cfg(windows)]
                        {
                            status.code().unwrap_or(1)
                        }
                    },
                    stderr,
                    stdout,
                };
            }
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(50)),
            _ => {
                gpui_terminate_remote_process(&mut child);
                let _ = child.wait();
                let _ = writer.join();
                return GpuiRemoteProcessResult {
                    exit_code: 124,
                    stderr: "Remote SSH input command timed out.".to_string(),
                    stdout: String::new(),
                };
            }
        }
    }
}

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
pub(crate) fn gpui_remote_process_launch_input_is_safe(
    executable: &str,
    arguments: &[String],
    environment: Option<&HashMap<String, String>>,
) -> bool {
    if executable.contains('\0') || arguments.iter().any(|argument| argument.contains('\0')) {
        return false;
    }
    if let Some(environment) = environment {
        for (key, value) in environment {
            if key.contains('\0') || value.contains('\0') {
                return false;
            }
        }
    }
    true
}

#[cfg(unix)]
pub(crate) fn gpui_terminate_remote_process(child: &mut Child) {
    unsafe extern "C" {
        fn kill(pid: i32, sig: i32) -> i32;
    }
    const SIGTERM: i32 = 15;
    unsafe {
        let _ = kill(child.id() as i32, SIGTERM);
    }
}
