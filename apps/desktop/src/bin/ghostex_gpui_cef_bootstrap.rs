#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]
#![cfg_attr(not(target_os = "windows"), allow(dead_code))]

//! The Windows release entry point (`Ghostex.exe`) that starts the real app,
//! `ghostex-gpui-runtime.exe`.
//!
//! CDXC:CefRuntime 2026-12-03 WHY:
//! The web runtime (CEF) is installed apart from the app (app/helpers/web_runtime.rs). The runtime delay-loads libcef.dll and installs CEF itself, so this launcher only starts it. Linux has no launcher any more (user, Q5946: drop the separate setup program): its runtime loads libcef.so by path the same way (cef/linux_libcef_loader.rs) and `Ghostex` is a link to it, so no Linux setup window is ever drawn. Supersedes the 2026-09-28 note that kept a Linux setup window here.

#[cfg(target_os = "windows")]
#[path = "../windows_cli_link.rs"]
mod windows_cli_link;
#[cfg(target_os = "windows")]
#[path = "../windows_updater.rs"]
mod windows_updater;
#[cfg(target_os = "windows")]
#[path = "../windows_url_scheme.rs"]
mod windows_url_scheme;

#[cfg(target_os = "windows")]
use std::{
    env,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

/// The real app next to this launcher.
#[cfg(target_os = "windows")]
fn runtime_executable() -> Result<PathBuf, String> {
    let executable_dir = env::current_exe()
        .ok()
        .and_then(|path| path.parent().map(Path::to_path_buf))
        .ok_or_else(|| "Ghostex could not resolve its installed runtime directory.".to_string())?;
    let runtime_executable = executable_dir.join("ghostex-gpui-runtime.exe");
    if !runtime_executable.is_file() {
        return Err(format!(
            "The installed Ghostex runtime is missing at {}.",
            runtime_executable.display()
        ));
    }
    Ok(runtime_executable)
}

/// Starts the runtime with this launcher's arguments.
#[cfg(target_os = "windows")]
fn launch_windows_runtime() -> Result<(), String> {
    let mut command = Command::new(runtime_executable()?);
    command.args(env::args_os().skip(1)).stdin(Stdio::null());
    if let Some(user_profile) = env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .filter(|path| path.is_dir())
    {
        /*
        CDXC:PlatformSupport 2026-08-09:
        Velopack starts Ghostex with its installed `current` directory as
        the working directory. The real runtime launches long-lived WSL
        processes, so inheriting that directory keeps it open after the UI
        exits and prevents uninstall from removing the install root. Give
        the runtime a stable per-user working directory before it creates
        any descendants; explicit terminal/project cwd handling remains in
        the Windows terminal backend.
        */
        command.current_dir(user_profile);
    }
    command
        .spawn()
        .map(|_| ())
        .map_err(|error| format!("Ghostex could not start: {error}"))
}

#[cfg(target_os = "windows")]
fn show_windows_launch_failure(message: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
    let wide = |text: &str| {
        text.encode_utf16()
            .chain(std::iter::once(0))
            .collect::<Vec<u16>>()
    };
    let text = wide(message);
    let caption = wide("Ghostex");
    // SAFETY: both strings are NUL-terminated UTF-16 buffers that outlive the call.
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            text.as_ptr(),
            caption.as_ptr(),
            MB_OK | MB_ICONERROR,
        );
    }
}

#[cfg(target_os = "windows")]
fn main() {
    windows_updater::run_startup_hooks();
    if let Err(message) = launch_windows_runtime() {
        show_windows_launch_failure(&message);
    }
}

#[cfg(not(target_os = "windows"))]
fn main() {}
