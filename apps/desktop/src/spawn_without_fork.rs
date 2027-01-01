//! Starting child processes on macOS with `posix_spawn` instead of `fork`, for the spawns that
//! need their own session (terminals and detached helpers).
//!
//! CDXC:Terminal 2026-12-03 WHY:
//! GitHub #1043: terminals were started through portable-pty, whose `pre_exec` (setsid, TIOCSCTTY, closing descriptors) makes std's `Command` fork the whole app. A forked copy of a process that has CEF and XPC loaded runs libSystem's atfork handlers before `exec`; `xpc_atfork_child` released a CEF-owned object there and the child crashed before `exec` (three times on 12.6.0, from a terminal spawned during a frame). `posix_spawn` runs no code of ours or of the frameworks in the child, so terminals start with `POSIX_SPAWN_SETSID` and the slave tty as fds 0 to 2. A spawn file action's open of the tty does not make it the controlling terminal (without one, Ctrl-C and resize signals never reach the program), so `/bin/bash` opens it once in the new session and then `exec`s the program (checked on macOS 27 with `ps -o tpgid,tt`). `/bin/sh` is not used because a user can point it at dash, which has no `exec -a`. Do not go back to a `pre_exec` closure or any other `fork` path for these spawns.
//! The same crash also quit Ghostex. Ghostty's in-process Breakpad handler owns the app's task exception ports, and children inherit task exception ports (also across `exec`), so a crash in any child is delivered to Ghostex's handler thread. Breakpad passes a crash of another task to libSystem's `exc_server`, which looks up `catch_exception_raise` with `dlsym`; the executable exports no symbols (`-no_exported_symbols` in build.rs, and `strip`), so `exc_server` ends the app with exit status 1 and no crash report. Children started here therefore get the default exception ports back, so their crashes go to the system crash reporter.

use portable_pty::{Child, CommandBuilder, MasterPty, SlavePty};

/// Spawns `command` on the pty `master`/`slave` pair. On macOS this never forks the app; elsewhere,
/// and when the pty has no device path, it uses portable-pty's own spawn.
pub(crate) fn spawn_pty_command(
    master: &dyn MasterPty,
    slave: &dyn SlavePty,
    command: CommandBuilder,
) -> anyhow::Result<Box<dyn Child + Send + Sync>> {
    #[cfg(target_os = "macos")]
    if let Some(tty_path) = master.tty_name() {
        return macos::spawn_on_terminal(&tty_path, &command)
            .map(|child| Box::new(child) as Box<dyn Child + Send + Sync>);
    }
    #[cfg(not(target_os = "macos"))]
    let _ = master;
    slave.spawn_command(command)
}

/// Starts `program args…` detached in its own session, with stdio on /dev/null and this process's
/// environment, without forking the app. The child is not waited for.
#[cfg(target_os = "macos")]
pub(crate) fn spawn_detached_session(
    program: &std::path::Path,
    args: &[std::ffi::OsString],
) -> std::io::Result<u32> {
    macos::spawn_detached_session(program, args)
}

#[cfg(target_os = "macos")]
mod macos {
    use std::{
        collections::BTreeMap,
        ffi::{CStr, CString, OsStr, OsString},
        io,
        os::unix::{ffi::OsStrExt, process::ExitStatusExt},
        path::{Component, Path, PathBuf},
        ptr,
        time::Duration,
    };

    use anyhow::{Context as _, bail};
    use portable_pty::{Child, ChildKiller, CommandBuilder, ExitStatus};

    const POSIX_SPAWN_SETSID: libc::c_int = 0x0400;
    /// The exception types Breakpad registers for (`s_exception_mask` in its exception_handler.cc).
    /// SEE-ALSO: apps/desktop/src/bin/ghostex_gpui_cef_helper.rs (`restore_default_exception_ports`).
    const BREAKPAD_EXCEPTION_MASK: u32 = (1 << 1) | (1 << 2) | (1 << 3) | (1 << 6);
    const EXCEPTION_DEFAULT: libc::c_int = 1;
    #[cfg(target_arch = "aarch64")]
    const THREAD_STATE_NONE: libc::c_int = 5;
    #[cfg(target_arch = "x86_64")]
    const THREAD_STATE_NONE: libc::c_int = 13;

    unsafe extern "C" {
        fn posix_spawnattr_setexceptionports_np(
            attr: *mut libc::posix_spawnattr_t,
            mask: u32,
            new_port: libc::mach_port_t,
            behavior: libc::c_int,
            flavor: libc::c_int,
        ) -> libc::c_int;
    }

    enum ChildStdio<'a> {
        Null,
        Terminal { path: &'a CStr, controlling: bool },
    }

    struct SpawnRequest<'a> {
        program: &'a CStr,
        argv: &'a [CString],
        envp: &'a [CString],
        cwd: Option<&'a CStr>,
        stdio: ChildStdio<'a>,
    }

    fn check(code: libc::c_int) -> io::Result<()> {
        if code == 0 {
            Ok(())
        } else {
            Err(io::Error::from_raw_os_error(code))
        }
    }

    struct Attributes(libc::posix_spawnattr_t);

    impl Drop for Attributes {
        fn drop(&mut self) {
            unsafe {
                libc::posix_spawnattr_destroy(&mut self.0);
            }
        }
    }

    struct FileActions(libc::posix_spawn_file_actions_t);

    impl Drop for FileActions {
        fn drop(&mut self) {
            unsafe {
                libc::posix_spawn_file_actions_destroy(&mut self.0);
            }
        }
    }

    /// Starts the program as the leader of a new session, with every signal at its default action,
    /// an empty signal mask, no descriptors but 0 to 2, and the default exception ports.
    fn spawn_in_new_session(request: &SpawnRequest<'_>) -> io::Result<libc::pid_t> {
        let mut argv: Vec<*mut libc::c_char> = request
            .argv
            .iter()
            .map(|arg| arg.as_ptr().cast_mut())
            .collect();
        argv.push(ptr::null_mut());
        let mut envp: Vec<*mut libc::c_char> = request
            .envp
            .iter()
            .map(|entry| entry.as_ptr().cast_mut())
            .collect();
        envp.push(ptr::null_mut());

        // SAFETY: every pointer handed to posix_spawn* points into `request`, `argv` or `envp`,
        // which outlive the call; the attribute and file-action objects are initialised before use
        // and destroyed by their guards.
        unsafe {
            let mut attributes = Attributes(ptr::null_mut());
            check(libc::posix_spawnattr_init(&mut attributes.0))?;
            let mut file_actions = FileActions(ptr::null_mut());
            check(libc::posix_spawn_file_actions_init(&mut file_actions.0))?;

            let flags = POSIX_SPAWN_SETSID
                | libc::POSIX_SPAWN_CLOEXEC_DEFAULT
                | libc::POSIX_SPAWN_SETSIGDEF
                | libc::POSIX_SPAWN_SETSIGMASK;
            check(libc::posix_spawnattr_setflags(
                &mut attributes.0,
                flags as libc::c_short,
            ))?;
            let mut all_signals: libc::sigset_t = std::mem::zeroed();
            libc::sigfillset(&mut all_signals);
            check(libc::posix_spawnattr_setsigdefault(
                &mut attributes.0,
                &all_signals,
            ))?;
            let mut no_signals: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&mut no_signals);
            check(libc::posix_spawnattr_setsigmask(
                &mut attributes.0,
                &no_signals,
            ))?;
            check(posix_spawnattr_setexceptionports_np(
                &mut attributes.0,
                BREAKPAD_EXCEPTION_MASK,
                0,
                EXCEPTION_DEFAULT,
                THREAD_STATE_NONE,
            ))?;

            match request.stdio {
                ChildStdio::Null => {
                    let null = c"/dev/null";
                    check(libc::posix_spawn_file_actions_addopen(
                        &mut file_actions.0,
                        0,
                        null.as_ptr(),
                        libc::O_RDONLY,
                        0,
                    ))?;
                    check(libc::posix_spawn_file_actions_addopen(
                        &mut file_actions.0,
                        1,
                        null.as_ptr(),
                        libc::O_WRONLY,
                        0,
                    ))?;
                    check(libc::posix_spawn_file_actions_adddup2(
                        &mut file_actions.0,
                        1,
                        2,
                    ))?;
                }
                ChildStdio::Terminal { path, controlling } => {
                    let mode = if controlling {
                        libc::O_RDWR
                    } else {
                        libc::O_RDWR | libc::O_NOCTTY
                    };
                    check(libc::posix_spawn_file_actions_addopen(
                        &mut file_actions.0,
                        0,
                        path.as_ptr(),
                        mode,
                        0,
                    ))?;
                    check(libc::posix_spawn_file_actions_adddup2(
                        &mut file_actions.0,
                        0,
                        1,
                    ))?;
                    check(libc::posix_spawn_file_actions_adddup2(
                        &mut file_actions.0,
                        0,
                        2,
                    ))?;
                }
            }
            if let Some(cwd) = request.cwd {
                check(libc::posix_spawn_file_actions_addchdir_np(
                    &mut file_actions.0,
                    cwd.as_ptr(),
                ))?;
            }

            let mut pid: libc::pid_t = 0;
            check(libc::posix_spawn(
                &mut pid,
                request.program.as_ptr(),
                &file_actions.0,
                &attributes.0,
                argv.as_ptr(),
                envp.as_ptr(),
            ))?;
            Ok(pid)
        }
    }

    fn c_string(value: &OsStr) -> io::Result<CString> {
        CString::new(value.as_bytes()).map_err(|_| {
            io::Error::new(io::ErrorKind::InvalidInput, "nul byte in a spawn argument")
        })
    }

    fn environment_entries(
        environment: impl IntoIterator<Item = (OsString, OsString)>,
    ) -> io::Result<Vec<CString>> {
        environment
            .into_iter()
            .map(|(key, value)| {
                let mut entry = key;
                entry.push("=");
                entry.push(value);
                c_string(&entry)
            })
            .collect()
    }

    pub(super) fn spawn_detached_session(program: &Path, args: &[OsString]) -> io::Result<u32> {
        let program = c_string(program.as_os_str())?;
        let mut argv = vec![program.clone()];
        for arg in args {
            argv.push(c_string(arg)?);
        }
        let envp = environment_entries(std::env::vars_os())?;
        let pid = spawn_in_new_session(&SpawnRequest {
            program: &program,
            argv: &argv,
            envp: &envp,
            cwd: None,
            stdio: ChildStdio::Null,
        })?;
        Ok(pid as u32)
    }

    fn is_executable_file(path: &Path) -> bool {
        let Ok(c_path) = c_string(path.as_os_str()) else {
            return false;
        };
        !path.is_dir() && unsafe { libc::access(c_path.as_ptr(), libc::X_OK) } == 0
    }

    /// The executable portable-pty's `CommandBuilder::as_command` would run for `exe`.
    fn resolve_program(
        command: &CommandBuilder,
        exe: &OsStr,
        cwd: &Path,
    ) -> anyhow::Result<PathBuf> {
        let exe_path = Path::new(exe);
        if exe_path.is_absolute() {
            if is_executable_file(exe_path) {
                return Ok(exe_path.to_path_buf());
            }
            bail!(
                "Unable to spawn {} because it is not an executable file",
                exe_path.display()
            );
        }
        if matches!(
            exe_path.components().next(),
            Some(Component::CurDir | Component::ParentDir)
        ) {
            let candidate = cwd.join(exe_path);
            if is_executable_file(&candidate) {
                return Ok(candidate);
            }
            bail!(
                "Unable to spawn {} because it is not an executable file",
                candidate.display()
            );
        }
        let search = command
            .get_env("PATH")
            .context("Unable to resolve the PATH")?;
        for entry in std::env::split_paths(search) {
            let candidate = cwd.join(entry).join(exe_path);
            if is_executable_file(&candidate) {
                return Ok(candidate);
            }
        }
        bail!(
            "Unable to spawn {} because it was not found in PATH",
            exe_path.display()
        )
    }

    /// Run by `/bin/bash` started as `sh` (POSIX mode, no startup files) in the new session: opening
    /// the tty there makes it the controlling terminal, then `exec` replaces bash with the program
    /// under the same pid, with its own argv[0]. Uses positional parameters only, so no variable
    /// of the environment is changed; bash itself only sets `PWD` to the working directory.
    const CONTROLLING_TERMINAL_TRAMPOLINE: &str =
        r#"exec 3<>"$1" 3>&-; shift; exec -a "$1" "${@:2}""#;

    /// Spawns `command` the way portable-pty's Unix `spawn_command` does (same program lookup,
    /// login-shell argv0 for the default program, working directory, environment with `SHELL`,
    /// new session with the pty as controlling terminal, default signal dispositions, no other
    /// descriptors), without forking.
    pub(super) fn spawn_on_terminal(
        tty_path: &Path,
        command: &CommandBuilder,
    ) -> anyhow::Result<SpawnedChild> {
        let home = command
            .get_env("HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(PathBuf::from))
            .unwrap_or_else(|| PathBuf::from("/"));
        let cwd = command
            .get_cwd()
            .map(PathBuf::from)
            .filter(|dir| dir.is_dir())
            .unwrap_or(home);
        let shell = command.get_shell();
        let (program, argv) = if command.is_default_prog() {
            let basename = shell.rsplit('/').next().unwrap_or(&shell);
            (
                PathBuf::from(&shell),
                vec![OsString::from(format!("-{basename}"))],
            )
        } else {
            let args = command.get_argv();
            (resolve_program(command, &args[0], &cwd)?, args.clone())
        };

        let mut environment = BTreeMap::new();
        environment.insert(OsString::from("SHELL"), OsString::from(&shell));
        for (key, value) in command.iter_full_env_as_str() {
            environment.insert(OsString::from(key), OsString::from(value));
        }

        let controlling = command.get_controlling_tty();
        let (program, argv) = if controlling {
            // CONTROLLING_TERMINAL_TRAMPOLINE <tty> <argv0> <program> <args…>
            let mut trampoline = vec![
                OsString::from("sh"),
                OsString::from("-c"),
                OsString::from(CONTROLLING_TERMINAL_TRAMPOLINE),
                OsString::from("ghostex-pty"),
                tty_path.as_os_str().to_owned(),
                argv[0].clone(),
                program.into_os_string(),
            ];
            trampoline.extend(argv[1..].iter().cloned());
            (PathBuf::from("/bin/bash"), trampoline)
        } else {
            (program, argv)
        };

        let program = c_string(program.as_os_str())?;
        let argv = argv
            .iter()
            .map(|arg| c_string(arg))
            .collect::<io::Result<Vec<_>>>()?;
        let envp = environment_entries(environment)?;
        let cwd = c_string(cwd.as_os_str())?;
        let tty_path = c_string(tty_path.as_os_str())?;
        let pid = spawn_in_new_session(&SpawnRequest {
            program: &program,
            argv: &argv,
            envp: &envp,
            cwd: Some(&cwd),
            stdio: ChildStdio::Terminal {
                path: &tty_path,
                controlling,
            },
        })?;
        Ok(SpawnedChild {
            pid: pid as u32,
            status: None,
        })
    }

    fn send_signal(pid: u32, signal: libc::c_int) -> io::Result<()> {
        if unsafe { libc::kill(pid as libc::pid_t, signal) } == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }

    /// A terminal child started by [`spawn_on_terminal`]. It behaves like portable-pty's
    /// `std::process::Child`: the exit status is kept once reaped, and `kill` sends SIGHUP and then
    /// SIGKILL after a short grace period.
    #[derive(Debug)]
    pub(super) struct SpawnedChild {
        pid: u32,
        status: Option<ExitStatus>,
    }

    impl SpawnedChild {
        fn reap(&mut self, options: libc::c_int) -> io::Result<Option<ExitStatus>> {
            if let Some(status) = &self.status {
                return Ok(Some(status.clone()));
            }
            loop {
                let mut raw = 0;
                let result = unsafe { libc::waitpid(self.pid as libc::pid_t, &mut raw, options) };
                if result == 0 {
                    return Ok(None);
                }
                if result == -1 {
                    let error = io::Error::last_os_error();
                    if error.kind() == io::ErrorKind::Interrupted {
                        continue;
                    }
                    return Err(error);
                }
                let status = ExitStatus::from(std::process::ExitStatus::from_raw(raw));
                self.status = Some(status.clone());
                return Ok(Some(status));
            }
        }
    }

    impl ChildKiller for SpawnedChild {
        fn kill(&mut self) -> io::Result<()> {
            if self.status.is_some() {
                return Ok(());
            }
            send_signal(self.pid, libc::SIGHUP)?;
            for attempt in 0..5 {
                if attempt > 0 {
                    std::thread::sleep(Duration::from_millis(50));
                }
                if let Ok(Some(_)) = self.try_wait() {
                    return Ok(());
                }
            }
            send_signal(self.pid, libc::SIGKILL)
        }

        fn clone_killer(&self) -> Box<dyn ChildKiller + Send + Sync> {
            Box::new(HangupSender { pid: self.pid })
        }
    }

    impl Child for SpawnedChild {
        fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
            self.reap(libc::WNOHANG)
        }

        fn wait(&mut self) -> io::Result<ExitStatus> {
            self.reap(0)?
                .ok_or_else(|| io::Error::other("waitpid returned no status"))
        }

        fn process_id(&self) -> Option<u32> {
            Some(self.pid)
        }
    }

    /// What `clone_killer` hands out, as portable-pty's own killer does on Unix: SIGHUP only.
    #[derive(Debug)]
    struct HangupSender {
        pid: u32,
    }

    impl ChildKiller for HangupSender {
        fn kill(&mut self) -> io::Result<()> {
            send_signal(self.pid, libc::SIGHUP)
        }

        fn clone_killer(&self) -> Box<dyn ChildKiller + Send + Sync> {
            Box::new(HangupSender { pid: self.pid })
        }
    }
}
