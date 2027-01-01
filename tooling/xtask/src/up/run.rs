//! The update's own process, apart from the terminal it was typed in, and the terminal's view of it.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use super::store;
use crate::bail;
use crate::start::windows::relay_new_output;
use crate::util::{sleep_ms, Res};

/// How long the process gets to show up (Windows starts it through the Task Scheduler).
const START_PATIENCE: Duration = Duration::from_secs(40);
const STOPPED: &str = "Stopped. Nothing was installed.";

fn file(name: &str) -> PathBuf {
    store::folder().join("run").join(name)
}

pub fn build_log_path() -> PathBuf {
    file("build.log")
}

pub fn build_log() -> String {
    String::from_utf8_lossy(&fs::read(build_log_path()).unwrap_or_default()).into_owned()
}

/// "1:30 PM"
fn clock() -> String {
    let stamp = crate::util::local_timestamp();
    let time = stamp.split_once(' ').map_or("", |(_, time)| time);
    let (clock, half) = time.split_once(' ').unwrap_or((time, ""));
    let minutes = clock.rsplit_once(':').map_or(clock, |(minutes, _)| minutes);
    format!(
        "{} {}",
        minutes.trim_start_matches('0'),
        half.to_uppercase()
    )
}

/// One line for the user. Written to the log itself, because the start that installs has its own output elsewhere.
pub fn say(line: &str) {
    let written = OpenOptions::new()
        .append(true)
        .open(file("log.txt"))
        .and_then(|mut log| writeln!(log, "{:>8}  {line}", clock()));
    if written.is_err() {
        println!("{line}");
    }
}

fn worker_pid() -> Option<u32> {
    fs::read_to_string(file("pid")).ok()?.trim().parse().ok()
}

#[cfg(unix)]
fn alive(pid: u32) -> bool {
    unsafe { libc::kill(pid as i32, 0) == 0 }
}

#[cfg(windows)]
fn alive(pid: u32) -> bool {
    crate::util::pid_alive(pid)
}

pub fn is_running() -> bool {
    !file("result").exists() && worker_pid().is_some_and(alive)
}

/// Variables that say how to build and where to install, as opposed to the marks of the session this was typed in.
fn is_setting(key: &str) -> bool {
    ["GHOSTEX_GPUI_", "GHOSTEX_START_", "GHOSTEX_WINDOWS_"]
        .iter()
        .any(|prefix| key.starts_with(prefix))
        || ["GHOSTEX_HOME", "GHOSTEX_INSTALL_DIR", "ZMX_ROOT"].contains(&key)
}

/// Starts `cargo xtask up --worker`, which goes on when this terminal, its session or its Ghostex ends.
pub fn start_worker(flags: &[&str]) -> Res<Option<Child>> {
    let folder = store::make_folder()?.join("run");
    fs::create_dir_all(&folder)?;
    // Held until the new process can be seen, so of two started at once the second follows the first.
    let starting = fs::File::create(store::folder().join("starting"))?;
    starting.lock()?;
    if is_running() {
        println!("An update already runs. Showing it:");
        return Ok(None);
    }
    for name in [
        "pid",
        "result",
        "cancel",
        "replacing",
        "stopped",
        "build.log",
    ] {
        let _ = fs::remove_file(folder.join(name));
    }
    let _ = fs::remove_file(folder.join("log.txt"));
    // Appending, because the start that installs writes its lines here too.
    let log = OpenOptions::new()
        .create(true)
        .append(true)
        .open(folder.join("log.txt"))?;
    let program = std::env::current_exe()?;
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let own_scope = cfg!(target_os = "linux")
            && crate::util::stdout_if_ok(Command::new("systemd-run").args([
                "--user",
                "--scope",
                "--collect",
                "--quiet",
                "--",
                "true",
            ]))
            .is_some();
        let mut command = if own_scope {
            let mut scope = Command::new("systemd-run");
            scope
                .args(["--user", "--scope", "--collect", "--quiet"])
                .args(["--description=cargo up", "--"])
                .arg(&program);
            scope
        } else {
            Command::new(&program)
        };
        command
            .args(["up", "--worker"])
            .args(flags)
            .current_dir(crate::util::root())
            .stdin(Stdio::null())
            .stderr(log.try_clone()?)
            .stdout(log);
        // The session it was typed in ends processes that carry its marks.
        for (key, _) in std::env::vars() {
            if !is_setting(&key) && crate::linux_desktop::is_shell_session_variable(&key) {
                command.env_remove(key);
            }
        }
        unsafe {
            command.pre_exec(|| {
                libc::setsid();
                Ok(())
            });
        }
        let worker = command.spawn()?;
        fs::write(file("pid"), worker.id().to_string())?;
        Ok(Some(worker))
    }
    /*
    CDXC:Build 2027-01-01 WHY:
    `cargo run` puts its children in a job Windows ends together with the terminal, and refuses to let one leave it, so the update runs from the Task Scheduler, as the install of a session-0 start does (DesktopTask). It shows as a small window on the desktop.
    */
    #[cfg(windows)]
    {
        drop(log);
        // A percent sign is a variable in a batch file.
        let quoted = |text: String| text.replace('%', "%%");
        let mut script = format!(
            "@echo off\r\nchcp 65001 >nul\r\ntitle Updating Ghostex - closing this window stops it\r\necho Updating Ghostex. This window closes by itself.\r\ncd /d \"{}\"\r\n",
            quoted(crate::util::root().display().to_string())
        );
        for (key, value) in std::env::vars() {
            // The task starts from the user's own environment; this terminal may say more. A batch line has room for 8191 characters.
            let wanted = is_setting(&key)
                || ["PATH", "CARGO_BUILD_JOBS"].contains(&key.to_uppercase().as_str());
            if wanted && value.len() < 8000 && !value.contains(['"', '\r', '\n']) {
                script += &format!("set \"{key}={}\"\r\n", quoted(value));
            }
        }
        script += &format!(
            "\"{}\" up --worker {}\r\n",
            quoted(program.display().to_string()),
            flags.join(" ")
        );
        let path = folder.join("update.cmd");
        fs::write(&path, script)?;
        // Its definition goes away once it runs; the process stays.
        drop(crate::start::windows::DesktopTask::run(
            "Ghostex cargo up".into(),
            &path,
        )?);
        let began = Instant::now();
        while worker_pid().is_none() && began.elapsed() < START_PATIENCE {
            sleep_ms(100);
        }
        Ok(None)
    }
}

/// Said by the update's process as soon as it runs, so a second `cargo up` shows this one instead of starting another.
pub fn announce() -> Res {
    #[cfg(windows)]
    write_to_log()?;
    Ok(fs::write(file("pid"), std::process::id().to_string())?)
}

/// Everything this process prints goes to the log from here on. A batch file's own `>>` would keep the start that installs from writing its lines there too.
#[cfg(windows)]
fn write_to_log() -> Res {
    use std::os::windows::io::IntoRawHandle;
    #[link(name = "kernel32")]
    extern "system" {
        fn SetStdHandle(which: u32, handle: *mut std::ffi::c_void) -> i32;
    }
    const STD_OUTPUT_HANDLE: u32 = -11i32 as u32;
    const STD_ERROR_HANDLE: u32 = -12i32 as u32;
    for which in [STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
        let log = OpenOptions::new()
            .create(true)
            .append(true)
            .open(file("log.txt"))?;
        // Open until the process ends.
        unsafe { SetStdHandle(which, log.into_raw_handle()) };
    }
    Ok(())
}

/// Ends the update's process: the result is there for the terminal, or for `--last`.
pub fn finish(result: Res<i32>) -> i32 {
    let code = result.unwrap_or_else(|why| {
        println!("{why}");
        1
    });
    let _ = std::io::stdout().flush();
    let _ = fs::write(file("result"), code.to_string());
    code
}

static INTERRUPTED: AtomicBool = AtomicBool::new(false);

#[cfg(unix)]
fn catch_ctrl_c() {
    extern "C" fn caught(_: libc::c_int) {
        INTERRUPTED.store(true, Ordering::SeqCst);
        // A second one ends this view right away.
        unsafe { libc::signal(libc::SIGINT, libc::SIG_DFL) };
    }
    unsafe { libc::signal(libc::SIGINT, caught as *const () as libc::sighandler_t) };
}

#[cfg(windows)]
fn catch_ctrl_c() {
    #[link(name = "kernel32")]
    extern "system" {
        fn SetConsoleCtrlHandler(handler: unsafe extern "system" fn(u32) -> i32, add: i32) -> i32;
    }
    unsafe extern "system" fn caught(event: u32) -> i32 {
        i32::from(event == 0 && !INTERRUPTED.swap(true, Ordering::SeqCst))
    }
    unsafe { SetConsoleCtrlHandler(caught, 1) };
}

/// Shows the update's lines as they are written, until it ends. Ctrl+C stops the update itself, as long as nothing is being replaced.
pub fn follow(mut worker: Option<Child>) -> Res<i32> {
    catch_ctrl_c();
    let began = Instant::now();
    let mut offset = 0;
    let mut told = false;
    let mut polls = 0u32;
    loop {
        // Read before the lines, so none written before it is missed.
        let result = fs::read_to_string(file("result"))
            .ok()
            .and_then(|code| code.trim().parse().ok());
        relay_new_output(&file("log.txt"), &mut offset);
        if let Some(code) = result {
            return Ok(code);
        }
        if INTERRUPTED.load(Ordering::SeqCst) && !told {
            told = true;
            fs::write(file("cancel"), "")?;
            println!(
                "{}",
                if replacing() {
                    "Ghostex is being replaced right now, so this finishes first."
                } else {
                    "Stopping..."
                }
            );
        }
        polls += 1;
        // Asking Windows for a process is slow, so not every time.
        if polls % 20 == 0 {
            let ended = match &mut worker {
                Some(child) => child.try_wait()?.is_some(),
                None => match worker_pid() {
                    Some(pid) => !alive(pid),
                    None => began.elapsed() > START_PATIENCE,
                },
            };
            if ended && !file("result").exists() {
                bail!(
                    "The update ended without a result. Its output so far: {}",
                    build_log_path().display()
                );
            }
        }
        sleep_ms(250);
    }
}

pub fn show_last() -> Res<i32> {
    if is_running() {
        return follow(None);
    }
    let Ok(log) = fs::read_to_string(file("log.txt")) else {
        println!("cargo up has not run here yet.");
        return Ok(0);
    };
    print!("{log}");
    let result = fs::read_to_string(file("result"));
    if result.is_err() {
        println!("It ended without a result, for example because the computer went off.");
    }
    Ok(result
        .ok()
        .and_then(|code| code.trim().parse().ok())
        .unwrap_or(1))
}

fn cancelled() -> bool {
    file("cancel").exists()
}

pub fn stop_if_asked() -> Res {
    if cancelled() {
        bail!("{STOPPED}");
    }
    Ok(())
}

/// From here on the installed app changes, and Ctrl+C no longer stops it.
pub fn begin_replacing() -> Res {
    fs::write(file("replacing"), "")?;
    stop_if_asked().inspect_err(|_| {
        let _ = fs::remove_file(file("replacing"));
    })
}

/// Why the start that installs stopped before it changed anything; its own output is among the build's.
pub fn note_stop(why: &str) {
    let _ = fs::write(file("stopped"), why);
}

pub fn noted_stop() -> Option<String> {
    fs::read_to_string(file("stopped")).ok()
}

pub fn replacing() -> bool {
    file("replacing").exists()
}

/// Runs a start with its output in the build log, and ends it with everything it started when the user presses Ctrl+C. Returns its exit code and how long it worked, without the wait for its turn.
pub fn build(command: &mut Command) -> Res<(i32, Duration)> {
    let log = OpenOptions::new()
        .create(true)
        .append(true)
        .open(build_log_path())?;
    let mut child = command
        .stdin(Stdio::null())
        .stderr(log.try_clone()?)
        .stdout(log)
        .spawn()
        .map_err(|error| crate::util::spawn_error(command, error))?;
    let mut began = Instant::now();
    // None: not looked at yet, or it never had to wait.
    let mut waiting = None;
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok((status.code().unwrap_or(1), began.elapsed()));
        }
        if cancelled() && !replacing() {
            end_tree(child.id());
            let _ = child.wait();
            bail!("{STOPPED}");
        }
        if cfg!(target_os = "linux") && waiting != Some(false) {
            let log = build_log();
            if waiting.is_none() && log.contains("test-slot: waiting to start") {
                waiting = Some(true);
                say("Other heavy work runs on this computer. This one is next and starts by itself.");
            }
            // The start's own first line.
            if log.contains("\n[1] ") || log.starts_with("[1] ") {
                if waiting == Some(true) {
                    say("Its turn has come, building now.");
                    began = Instant::now();
                }
                waiting = Some(false);
            }
        }
        sleep_ms(500);
    }
}

/// Every process below `pid` is listed before any is ended: a build's helpers have process groups of their own.
#[cfg(unix)]
fn end_tree(pid: u32) {
    let listed = crate::util::stdout_if_ok(Command::new("ps").args(["-axo", "pid=,ppid="]))
        .unwrap_or_default();
    let pairs: Vec<(u32, u32)> = listed
        .lines()
        .filter_map(|line| {
            let mut words = line.split_whitespace().map(|word| word.parse().ok());
            Some((words.next()??, words.next()??))
        })
        .collect();
    let mut ending = vec![pid];
    let mut next = 0;
    while next < ending.len() {
        let parent = ending[next];
        ending.extend(
            pairs
                .iter()
                .filter(|(_, above)| *above == parent)
                .map(|(pid, _)| *pid),
        );
        next += 1;
    }
    for pid in ending {
        crate::util::kill_pid(pid as i32, false);
    }
}

#[cfg(windows)]
fn end_tree(pid: u32) {
    let _ =
        crate::util::output(Command::new("taskkill").args(["/T", "/F", "/PID", &pid.to_string()]));
}
