//! `cargo xtask rebuild` (macOS and Linux): one unattended `cargo xtask start` for a coordinator's background shell. It refuses to build other sessions' uncommitted edits, checks that this shell can sign (macOS) or that there is a desktop to open the app in (Linux), writes the start into a numbered log, retries known kache failures once, and ends with a short summary.
//!
//! CDXC:Build 2026-11-05 DECISION:
//! User (Q1233): the coordinator's rebuild should be "just a command for this repo", not a ghostex CLI verb, so a coordinator no longer starts a thread per rebuild only to run `cargo xtask start` into a log and check what restarted.
//! Building only committed code: the build has to read its sources from this checkout, because cargo's incremental caches, kache, build-cache.sh stamps and the signed staged bundle are all keyed to these paths. A worktree, stash or exported copy would either touch other sessions' live edits or rebuild from cold in a folder the user has to manage, so instead the command refuses while an uncommitted file would feed the build, lists those files, and waits for them to be committed with `--wait` (a thread's edit is usually minutes from its commit) or builds them anyway with `--allow-dirty`. Notes and docs (`*.md` outside `skills/`, `ai/`, `docs/`) and trees the desktop start never builds (`apps/mobile/`, `apps/gpui-web/`) don't count.
//! Signing: a shell whose macOS security session ended (a gxserver that outlived a logout, or one restarted from such a shell, starts its sessions there) cannot reach the keychain, so codesign fails with errSecInternalComponent after the whole build, and `launchctl print gui/<uid>` answers "141: Reentrancy avoided". A start from such a shell would also relaunch the app and gxserver into that dead session, so the command runs itself again as a launchd job in the current login (rebuild/relay.rs) and passes on its output and exit code, and stops before building, saying where to run it instead, only when launchd won't start that job.
//! SEE-ALSO: server/src/server/macos_login_recovery.rs, tooling/xtask/src/codesign.rs, tooling/xtask/src/rebuild/relay.rs.
//!
//! CDXC:Build 2026-11-14 DECISION:
//! User: the coordinator should rebuild and relaunch Ghostex on their Omarchy (Arch Linux) computer by itself "like I do on mac and windows". The Linux rebuild keeps the same contract and exit codes; there is nothing to sign, so exit 3 instead means there is no desktop session to open the app in (tooling/xtask/src/linux_desktop.rs), checked before building. It installs over the packaged app (/opt/ghostex) as the start does, and without kache on PATH it builds with cargo's wrapper turned off (RUSTC_WRAPPER empty) and says so, instead of failing every crate with "could not execute process `kache`".

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::util::{
    env_trimmed, format_duration, home_dir, local_timestamp, output, root, sleep_ms, stdout_if_ok,
    Res,
};
use crate::{bail, codesign, gxserver};

pub(crate) mod health;
#[cfg(unix)]
mod relay;

const USAGE: &str = "cargo xtask rebuild [--dry-run] [--allow-dirty] [--no-health-check] [--wait[=<minutes>]] [--log-dir <dir>] [--optimized] [--debug-info[=<level>]] [-- <more start arguments>]";

/// kunobi-ninja/kache#1810: kache sometimes fails to identify the compiler process; the same build passes when run again.
const KACHE_RUSTC_FLAKE: &str = "cannot read compiler process identity";
const KACHE_CXX_FLAKE: &str = "cannot pin compiler task: 5";
const DEFAULT_WAIT_MINUTES: u64 = 20;
const WAIT_POLL: Duration = Duration::from_secs(20);
#[cfg(target_os = "macos")]
const APP_EXECUTABLE: &str = "/Applications/Ghostex.app/Contents/MacOS/Ghostex";
/// How to get kache on Linux (CONTRIBUTING.md names the AUR and APT packages and cargo binstall).
const LINUX_KACHE_HINT: &str =
    "install it (Arch: `yay -S kache-bin && kache init`; others: CONTRIBUTING.md, Building from source)";

struct Options {
    dry_run: bool,
    health_check: bool,
    allow_dirty: bool,
    wait: Option<Duration>,
    log_dir: PathBuf,
    start_args: Vec<String>,
}

pub fn run(args: &[String]) -> Res<i32> {
    if !(cfg!(target_os = "macos") || cfg!(target_os = "linux")) || crate::start::runs_in_wsl() {
        bail!("cargo xtask rebuild runs on macOS and Linux; use cargo xtask start elsewhere.");
    }
    let opts = parse_options(args)?;
    crate::start::refuse_test_shell()?;
    let began = Instant::now();
    let kept_app = kept_app_summary(&opts.start_args);

    // 1. Only committed code, unless asked otherwise. A kept app is installed as it is, so this checkout's files don't count.
    let mut dirty = if kept_app.is_some() {
        Vec::new()
    } else {
        dirty_build_inputs()?
    };
    if !dirty.is_empty() && !opts.allow_dirty && !opts.dry_run {
        if let Some(wait) = opts.wait {
            println!(
                "Waiting up to {} for {} uncommitted build input(s) to be committed...",
                format_duration(wait),
                dirty.len()
            );
            let deadline = Instant::now() + wait;
            while !dirty.is_empty() && Instant::now() < deadline {
                std::thread::sleep(WAIT_POLL);
                dirty = dirty_build_inputs()?;
            }
        }
        if !dirty.is_empty() {
            println!(
                "Rebuild refused: {} uncommitted file(s) would be built into the app:",
                dirty.len()
            );
            print_paths(&dirty);
            println!("Wait for their sessions to commit (--wait), or build them anyway with --allow-dirty.");
            return Ok(2);
        }
    }

    // 2. This shell must be able to sign, and must be in the current login.
    if let Some(problem) = stale_login_session() {
        #[cfg(unix)]
        if std::env::var_os(relay::RELAYED_ENV).is_none() {
            match relay::Job::start(
                &std::env::current_exe()?,
                &[["rebuild".to_string()].as_slice(), args].concat(),
                &std::env::current_dir()?,
                &opts.log_dir,
            ) {
                Ok(job) => {
                    println!(
                        "This shell runs in an ended macOS login session ({problem}); re-running the rebuild as a launchd job in {} (the current login session):",
                        job.route
                    );
                    return job.wait(&mut std::io::stdout()).map_err(Into::into);
                }
                Err(why) => {
                    println!("Couldn't re-run the rebuild in the current login session: {why}.")
                }
            }
        }
        println!("Rebuild refused: {}", stale_session_advice(&problem));
        return Ok(3);
    }
    let Ready { desktop, identity } = match ready_to_start(kept_app.is_some(), true)? {
        Ok(ready) => ready,
        Err(why) => {
            println!("Rebuild refused: {why}");
            return Ok(3);
        }
    };

    let log_path = next_log_path(&opts.log_dir)?;
    let mut start = Command::new(std::env::current_exe()?);
    start
        .arg("start")
        .args(&opts.start_args)
        .current_dir(root());
    // The start finds a Zig of the right series by itself; a stale override in a long-lived agent shell made it fail.
    start.env_remove("GHOSTEX_ZIG").env_remove("ZIG");
    if let Some(identity) = &identity {
        start.env("GHOSTEX_GPUI_SIGN_IDENTITY", identity);
    }
    let kache = build_cache();
    if kache.is_none() && cfg!(target_os = "linux") {
        start.env("RUSTC_WRAPPER", "");
    }
    let head = git_head_summary();
    let built = if let Some(kept_app) = &kept_app {
        kept_app.clone()
    } else if dirty.is_empty() {
        format!("{head} (no uncommitted build inputs)")
    } else {
        format!(
            "{head} plus {} uncommitted file(s){}",
            dirty.len(),
            if opts.allow_dirty {
                " (--allow-dirty)"
            } else {
                ""
            }
        )
    };

    if opts.dry_run {
        println!("Dry run: nothing was built.");
        println!(
            "Would {}: {built}",
            if kept_app.is_some() {
                "install"
            } else {
                "build"
            }
        );
        if !dirty.is_empty() {
            println!(
                "Uncommitted build inputs (a real run {}):",
                if opts.allow_dirty {
                    "builds them because of --allow-dirty"
                } else {
                    "refuses until they are committed"
                }
            );
            print_paths(&dirty);
        }
        match &desktop {
            Some(desktop) => println!("Opens in: {desktop}"),
            None => println!(
                "Signing: {} (this shell can sign; login session is current)",
                identity.as_deref().unwrap_or("resolved by the start")
            ),
        }
        if cfg!(target_os = "linux") {
            println!("Build cache: {}", describe_build_cache(&kache));
        }
        println!("Would run: cargo xtask start {}", opts.start_args.join(" "));
        println!("Log: {}", log_path.display());
        println!("gxserver now: {}", describe_gxserver(read_gxserver()));
        println!("App now: {}", describe_pid(app_pid()));
        if opts.health_check {
            // The same check a real run makes a minute after the start, run now against the current gxserver without the wait.
            let verdict = health::check(
                read_gxserver().map(|run| run.pid),
                &health::LogMarks::now(),
                Duration::ZERO,
                Duration::from_secs(5),
            );
            println!(
                "Health now: {} (a real run checks {}s after the start; --no-health-check skips it)",
                verdict.line(),
                health::SETTLE.as_secs()
            );
        }
        return Ok(0);
    }

    // 3. Build, install, relaunch, and verify health.
    // Hold the shared start lock across both `cargo xtask start` and the post-start health check so
    // a concurrent `start`, `start-server`, or `rebuild` from any checkout cannot overwrite the
    // installed app or restart gxserver while this rebuild or its health check runs.
    let _lock = crate::util::acquire_start_lock("rebuild")?;
    start.env(crate::util::START_LOCK_HELD_ENV, "1");
    let gxserver_before = read_gxserver();
    let app_before = app_pid();
    let head_before = git_head();
    let log_marks = health::LogMarks::now();
    println!(
        "{} {built}; log: {}",
        if kept_app.is_some() {
            "Installing"
        } else {
            "Rebuilding"
        },
        log_path.display()
    );
    let mut code = run_start(&mut start, &log_path, "")?;
    let mut log_text = fs::read_to_string(&log_path).unwrap_or_default();
    let retry = if code == 0 {
        None
    } else {
        kache_retry(&mut start, &log_text)
    };
    let mut attempt_start = 0;
    if let Some(reason) = &retry {
        attempt_start = log_text.len();
        code = run_start(&mut start, &log_path, &format!("Retrying once {reason}."))?;
        log_text = fs::read_to_string(&log_path).unwrap_or_default();
    }

    // 4. Keep both attempts on disk, but summarize errors from the final attempt only.
    let final_log = log_text.get(attempt_start..).unwrap_or(&log_text);
    let elapsed = format_duration(began.elapsed());
    if code == 0 {
        println!("Rebuild succeeded in {elapsed}.");
    } else {
        println!("Rebuild FAILED (exit {code}) after {elapsed}.");
    }
    if let Some(reason) = retry {
        println!(
            "Retried once {reason}{}.",
            if code == 0 { "; the retry passed" } else { "" }
        );
    }
    println!(
        "{}: {built}",
        match (&kept_app, code) {
            (Some(_), 0) => "Installed",
            (Some(_), _) => "Tried to install",
            (None, _) => "Built",
        }
    );
    if kache.is_none() && cfg!(target_os = "linux") {
        println!("Build cache: {}", describe_build_cache(&kache));
    }
    let gxserver_after = wait_for_gxserver();
    println!(
        "gxserver: {}",
        match (&gxserver_before, &gxserver_after) {
            (_, None) => gxserver_missing(),
            (Some(before), Some(after)) if before.pid == after.pid => {
                format!("kept running (pid {})", after.pid)
            }
            (Some(before), Some(after)) => {
                format!("restarted (pid {} -> {})", before.pid, after.pid)
            }
            (None, Some(after)) => format!("started (pid {})", after.pid),
        }
    );
    let app_after = if code == 0 { wait_for_app() } else { app_pid() };
    println!(
        "App: {}",
        match (app_before, app_after) {
            (_, None) => "not running".to_string(),
            (Some(before), Some(after)) if before == after => {
                format!("pid {after} (not relaunched)")
            }
            (Some(before), Some(after)) => format!("relaunched (pid {before} -> {after})"),
            (None, Some(after)) => format!("launched (pid {after})"),
        }
    );
    let mut unhealthy = false;
    if code == 0 && opts.health_check {
        let verdict = health::check(
            gxserver_after.as_ref().map(|run| run.pid),
            &log_marks,
            health::SETTLE,
            health::SAMPLE_GAP,
        );
        println!("Health: {}", verdict.line());
        unhealthy = !verdict.healthy();
    }
    let changed = if kept_app.is_some() {
        None
    } else {
        tree_changed_during_build(&head_before, &dirty)
    };
    if let Some(changed) = changed {
        println!("Note: {changed}");
    }
    println!("Log: {}", log_path.display());
    if code != 0 {
        if final_log.contains("errSecInternalComponent") {
            let problem = stale_login_session().unwrap_or_default();
            println!(
                "{}",
                if problem.is_empty() {
                    signing_advice("errSecInternalComponent")
                } else {
                    stale_session_advice(&problem)
                }
            );
        }
        println!("Last error lines:");
        for line in error_lines(final_log) {
            println!("  {line}");
        }
    }
    println!("{}", local_timestamp());
    Ok(if unhealthy { 4 } else { code })
}

/// What a start from this shell needs, found before anything is built.
pub(crate) struct Ready {
    /// Linux: the desktop session the app opens in.
    desktop: Option<String>,
    /// macOS: the certificate to sign with, when one is known.
    pub(crate) identity: Option<String>,
}

/// Linux: the build tools (unless a kept app is installed), an app folder this user can write and a desktop to open it in. macOS: a certificate this shell can sign with. The error says what to do.
pub(crate) fn ready_to_start(kept_app: bool, installs: bool) -> Res<Result<Ready, String>> {
    let mut ready = Ready {
        desktop: None,
        identity: None,
    };
    if cfg!(target_os = "linux") {
        let missing = if kept_app {
            Vec::new()
        } else {
            missing_linux_build_tools()
        };
        if !missing.is_empty() {
            return Ok(Err(format!(
                "the Linux build needs {} on PATH (Arch: `sudo pacman -S {}`; bun from bun.sh, cargo from rustup).",
                missing.join(", "),
                missing
                    .iter()
                    .filter(|tool| ["cmake", "go", "ninja"].contains(*tool))
                    .copied()
                    .collect::<Vec<_>>()
                    .join(" ")
            )));
        }
        if !installs {
            return Ok(Ok(ready));
        }
        let installed = crate::start::linux_installed_app_path();
        if !user_can_write(&installed) {
            return Ok(Err(format!(
                "{} isn't writable by this user, so the install would ask for sudo, which an unattended rebuild can't answer; make it yours once (`sudo chown -R \"$USER\": {}`) or run cargo xtask start in a terminal.",
                installed.display(),
                installed.display()
            )));
        }
        match crate::linux_desktop::find() {
            Ok(desktop) => ready.desktop = Some(desktop.summary),
            Err(why) => return Ok(Err(format!("{why}."))),
        }
    }
    // A kept app has its signature.
    if cfg!(target_os = "macos") && !kept_app {
        ready.identity = env_trimmed("GHOSTEX_GPUI_SIGN_IDENTITY").or_else(codesign::remembered);
        if let Some(identity) = ready.identity.as_deref().filter(|name| *name != "-") {
            if let Some(failure) = codesign::signing_failure(identity) {
                return Ok(Err(signing_advice(&failure)));
            }
        }
    }
    Ok(Ok(ready))
}

/// Prepares `start` for one more try when the log shows a failure of kache that passes the second time, and says why.
pub(crate) fn kache_retry(start: &mut Command, log: &str) -> Option<String> {
    if cfg!(target_os = "macos") && cef_kache_failure(log) {
        // CMake can keep the absolute path to kache's c++ shim. Disabling Cargo's
        // rustc wrapper alone would still send the CEF build through kache.
        start.env("KACHE_DISABLED", "1").env("RUSTC_WRAPPER", "");
        return Some(format!(
            "without kache after cef-dll-sys hit \"{KACHE_CXX_FLAKE}\""
        ));
    }
    log.contains(KACHE_RUSTC_FLAKE)
        .then(|| format!("after kache's \"{KACHE_RUSTC_FLAKE}\" (kunobi-ninja/kache#1810)"))
}

fn parse_options(args: &[String]) -> Res<Options> {
    let mut opts = Options {
        dry_run: false,
        health_check: true,
        allow_dirty: false,
        wait: None,
        log_dir: home_dir().join(".local/share/agent-work/Ghostex/rebuilds"),
        start_args: Vec::new(),
    };
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--dry-run" => opts.dry_run = true,
            "--allow-dirty" => opts.allow_dirty = true,
            "--no-health-check" => opts.health_check = false,
            "--wait" => opts.wait = Some(Duration::from_secs(DEFAULT_WAIT_MINUTES * 60)),
            "--log-dir" => {
                let Some(dir) = iter.next() else {
                    bail!("--log-dir needs a folder.\nUsage: {USAGE}");
                };
                opts.log_dir = PathBuf::from(dir);
            }
            "--optimized" => opts.start_args.push(arg.clone()),
            "--" => opts.start_args.extend(iter.by_ref().cloned()),
            "--help" | "-h" => {
                println!("Usage: {USAGE}");
                std::process::exit(0);
            }
            other if other.starts_with("--wait=") => {
                let minutes: u64 = other["--wait=".len()..]
                    .parse()
                    .map_err(|_| format!("--wait takes whole minutes, got `{other}`."))?;
                opts.wait = Some(Duration::from_secs(minutes * 60));
            }
            other if other.starts_with("--debug-info") => opts.start_args.push(arg.clone()),
            other => bail!("Unknown argument `{other}`.\nUsage: {USAGE}"),
        }
    }
    if !opts.log_dir.is_absolute() {
        opts.log_dir = std::env::current_dir()?.join(&opts.log_dir);
    }
    // The start runs from the repository root, so a folder given relative to this shell has to be made absolute here.
    for arg in &mut opts.start_args {
        if let Some(folder) = arg.strip_prefix("--install-only=") {
            let folder = std::env::current_dir()?.join(folder);
            *arg = format!("--install-only={}", folder.display());
        }
    }
    Ok(opts)
}

/// Uncommitted paths (modified, staged, deleted, untracked, or a submodule with changes) that the desktop start reads.
fn dirty_build_inputs() -> Res<Vec<String>> {
    let out = output(Command::new("git").current_dir(root()).args([
        "status",
        "--porcelain=v1",
        "-z",
        "--untracked-files=all",
        "--ignore-submodules=none",
    ]))?;
    if !out.status.success() {
        bail!(
            "git status failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let mut entries = text.split('\0').filter(|entry| !entry.is_empty());
    let mut paths = Vec::new();
    while let Some(entry) = entries.next() {
        if entry.len() < 4 {
            continue;
        }
        let (status, path) = entry.split_at(3);
        // A rename or copy is followed by its source path.
        if status.starts_with('R') || status.starts_with('C') {
            entries.next();
        }
        if is_build_input(path) {
            paths.push(format!("{}{path}", status));
        }
    }
    Ok(paths)
}

pub(crate) fn is_build_input(path: &str) -> bool {
    const NOT_BUILT: [&str; 5] = ["ai/", "docs/", ".github/", "apps/mobile/", "apps/gpui-web/"];
    // Markdown under skills/ is bundled, and under server/src/ compiled in (include_str!: the
    // guides `ghostex … guide` prints, CDXC:AgentSkills 2026-11-20); everywhere else it is notes.
    let notes =
        path.ends_with(".md") && !path.starts_with("skills/") && !path.starts_with("server/src/");
    !notes && !NOT_BUILT.iter().any(|prefix| path.starts_with(prefix))
}

fn print_paths(paths: &[String]) {
    const SHOWN: usize = 40;
    for path in paths.iter().take(SHOWN) {
        println!("  {path}");
    }
    if paths.len() > SHOWN {
        println!("  ... and {} more", paths.len() - SHOWN);
    }
}

/// Why this shell is outside the current desktop login, when it is: `launchctl print gui/<uid>` fails ("141: Reentrancy avoided") from a security session that ended. macOS only: a Linux rebuild checks for a desktop to open the app in instead (linux_desktop::find).
#[cfg(not(target_os = "macos"))]
pub(crate) fn stale_login_session() -> Option<String> {
    None
}

/// Why this shell is outside the current desktop login, when it is: `launchctl print gui/<uid>` fails ("141: Reentrancy avoided") from a security session that ended.
#[cfg(target_os = "macos")]
pub(crate) fn stale_login_session() -> Option<String> {
    let uid = unsafe { libc::getuid() };
    let out = output(Command::new("launchctl").args(["print", &format!("gui/{uid}")])).ok()?;
    if out.status.success() {
        return None;
    }
    let said = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stderr),
        String::from_utf8_lossy(&out.stdout)
    );
    let said = said
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("no output")
        .to_string();
    Some(format!("launchctl print gui/{uid}: {said}"))
}

fn stale_session_advice(problem: &str) -> String {
    format!(
        "this shell runs in an ended macOS login session ({problem}), so codesign can't reach the keychain (errSecInternalComponent) and a start would relaunch the app there; run the rebuild from a session started since the last login (a new Ghostex session, or Terminal.app)."
    )
}

fn signing_advice(failure: &str) -> String {
    let manager = stdout_if_ok(Command::new("launchctl").arg("managername"))
        .map(|name| name.trim().to_string())
        .unwrap_or_default();
    let failure = failure.lines().next().unwrap_or(failure);
    if failure.contains("errSecInternalComponent") && !manager.is_empty() && manager != "Aqua" {
        format!(
            "codesign failed ({failure}) because this shell is in a {manager} session without keychain access; run the rebuild from a session inside the desktop login (a new Ghostex session, or Terminal.app)."
        )
    } else if failure.contains("no identity found") {
        format!(
            "codesign can't sign from this shell ({failure}); check GHOSTEX_GPUI_SIGN_IDENTITY against `security find-identity -v -p codesigning`."
        )
    } else {
        format!(
            "codesign can't sign from this shell ({failure}); unlock the login keychain in Terminal.app (`security unlock-keychain`) and run it again."
        )
    }
}

/// The next `rebuild-NNN.log` in `dir`.
fn next_log_path(dir: &Path) -> Res<PathBuf> {
    fs::create_dir_all(dir)?;
    let last = fs::read_dir(dir)?
        .flatten()
        .filter_map(|entry| {
            entry
                .file_name()
                .to_str()?
                .strip_prefix("rebuild-")?
                .strip_suffix(".log")?
                .parse::<u32>()
                .ok()
        })
        .max()
        .unwrap_or(0);
    Ok(dir.join(format!("rebuild-{:03}.log", last + 1)))
}

/// Runs the start with its output appended to the log; returns its exit code.
fn run_start(start: &mut Command, log_path: &Path, banner: &str) -> Res<i32> {
    let mut log = OpenOptions::new()
        .create(true)
        .append(true)
        .open(log_path)?;
    if !banner.is_empty() {
        writeln!(log, "\n==== {banner}")?;
    }
    writeln!(
        log,
        "==== {} $ cargo xtask {}",
        local_timestamp(),
        start
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join(" ")
    )?;
    let stderr: File = log.try_clone()?;
    let status = start
        .stdin(Stdio::null())
        .stdout(log)
        .stderr(stderr)
        .status()?;
    let code = status.code().unwrap_or(1);
    let mut log = OpenOptions::new().append(true).open(log_path)?;
    writeln!(log, "==== exit {code}")?;
    Ok(code)
}

fn cef_kache_failure(log: &str) -> bool {
    log.contains("kache")
        && (log.contains("cef-dll-sys") || log.contains("libcef_dll_wrapper"))
        && log
            .lines()
            .any(|line| line.trim_end().ends_with(KACHE_CXX_FLAKE))
}

/// The lines most likely to say why the start failed, or the end of the log.
pub(crate) fn error_lines(log: &str) -> Vec<String> {
    const KEEP: usize = 12;
    let lines: Vec<&str> = log
        .lines()
        .map(str::trim_end)
        .filter(|line| !line.trim().is_empty() && !line.starts_with("===="))
        .collect();
    let errors: Vec<&str> = lines
        .iter()
        .copied()
        .filter(|line| {
            let lower = line.to_ascii_lowercase();
            lower.contains("error") || lower.contains("failed") || lower.contains("errsec")
        })
        .collect();
    let chosen = if errors.is_empty() { &lines } else { &errors };
    chosen[chosen.len().saturating_sub(KEEP)..]
        .iter()
        .map(|line| {
            if line.chars().count() > 300 {
                format!("{}...", line.chars().take(300).collect::<String>())
            } else {
                line.to_string()
            }
        })
        .collect()
}

pub(crate) struct GxserverRun {
    pub(crate) pid: u64,
    /// The `/api/health/server` answer.
    health: serde_json::Value,
}

/// The pid and API address runtime/server.json records.
fn recorded_gxserver() -> Option<(u64, String)> {
    let record = gxserver::ghostex_state_dir()
        .join("gxserver")
        .join("runtime")
        .join("server.json");
    let parsed: serde_json::Value = serde_json::from_str(&fs::read_to_string(record).ok()?).ok()?;
    let pid = parsed.get("pid")?.as_u64()?;
    let port = parsed.get("port").and_then(|p| p.as_u64()).unwrap_or(58744);
    Some((pid, format!("http://127.0.0.1:{port}")))
}

/// The gxserver that runtime/server.json records, when it answers its health check.
pub(crate) fn read_gxserver() -> Option<GxserverRun> {
    let (pid, base_url) = recorded_gxserver()?;
    let token = gxserver::read_token()?;
    let health = gxserver::health(&base_url, &token, Duration::from_secs(2))?;
    Some(GxserverRun { pid, health })
}

/// Why no gxserver health came back: a 401 (it runs, but refuses the token) reads differently from silence.
fn gxserver_missing() -> String {
    let Some((_, base_url)) = recorded_gxserver() else {
        return "not answering (no runtime/server.json)".into();
    };
    let Some(token) = gxserver::read_token() else {
        return "not answering (no auth token)".into();
    };
    match gxserver::probe(&base_url, &token, Duration::from_secs(2)) {
        gxserver::Probe::Healthy(_) => "answering now".into(),
        probe if probe.answered() => format!("running, but {base_url} {}", probe.describe()),
        probe => format!("not answering ({base_url} {})", probe.describe()),
    }
}

pub(crate) fn wait_for_gxserver() -> Option<GxserverRun> {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        if let Some(run) = read_gxserver() {
            return Some(run);
        }
        if Instant::now() >= deadline {
            return None;
        }
        sleep_ms(500);
    }
}

fn describe_gxserver(run: Option<GxserverRun>) -> String {
    run.map_or_else(gxserver_missing, |run| format!("pid {}", run.pid))
}

/// The app a plain start installs over.
pub(crate) fn installed_app() -> PathBuf {
    if cfg!(target_os = "macos") {
        PathBuf::from("/Applications/Ghostex.app")
    } else if cfg!(windows) {
        crate::start::windows_installed_app_path()
    } else {
        crate::start::linux_installed_app_path()
    }
}

#[cfg(target_os = "macos")]
fn app_pid() -> Option<u32> {
    stdout_if_ok(Command::new("pgrep").args(["-f", &format!("^{APP_EXECUTABLE}$")]))?
        .lines()
        .find_map(|line| line.trim().parse().ok())
}

/// The installed app's main process: its launcher (`Ghostex`) replaces itself with `ghostex-gpui-runtime` in a release package, so either name counts; the CEF helpers don't.
#[cfg(not(target_os = "macos"))]
fn app_pid() -> Option<u32> {
    let installed = crate::start::linux_installed_app_path();
    let main = [
        installed.join("Ghostex"),
        installed.join("ghostex-gpui-runtime"),
    ];
    let mut pids: Vec<u32> = fs::read_dir("/proc")
        .ok()?
        .flatten()
        .filter_map(|entry| entry.file_name().to_str()?.parse::<u32>().ok())
        .filter(|pid| {
            fs::read_link(format!("/proc/{pid}/exe")).is_ok_and(|exe| main.contains(&exe))
        })
        .collect();
    pids.sort_unstable();
    pids.first().copied()
}

/// Whether this user can write `path` (or, before the first install, its parent folder), as the start's own sudo check decides.
#[cfg(unix)]
fn user_can_write(path: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let target = if path.exists() {
        path
    } else {
        path.parent().unwrap_or(path)
    };
    std::ffi::CString::new(target.as_os_str().as_bytes())
        .is_ok_and(|c| unsafe { libc::access(c.as_ptr(), libc::W_OK) } == 0)
}

#[cfg(not(unix))]
fn user_can_write(_path: &Path) -> bool {
    true
}

pub(crate) fn on_path(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|dir| dir.join(name))
        .find(|candidate| candidate.is_file())
}

/// kache, which the crates' `.cargo/config.toml` name as cargo's rustc wrapper.
pub(crate) fn build_cache() -> Option<PathBuf> {
    on_path("kache")
}

/// What the Linux start runs that a desktop install often lacks: cmake and ninja build CEF's wrapper (cef-dll-sys), go builds tailcat (server/package-remote-linux.mjs).
fn missing_linux_build_tools() -> Vec<&'static str> {
    ["cargo", "bun", "cmake", "ninja", "go"]
        .into_iter()
        .filter(|tool| on_path(tool).is_none())
        .collect()
}

fn describe_build_cache(kache: &Option<PathBuf>) -> String {
    match kache {
        Some(path) => format!("kache ({})", path.display()),
        None => format!("none: kache isn't on PATH, so Rust builds run without it (RUSTC_WRAPPER empty) and take longer; {LINUX_KACHE_HINT}"),
    }
}

fn wait_for_app() -> Option<u32> {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        if let Some(pid) = app_pid() {
            return Some(pid);
        }
        if Instant::now() >= deadline {
            return None;
        }
        sleep_ms(500);
    }
}

fn describe_pid(pid: Option<u32>) -> String {
    pid.map_or("not running".into(), |pid| format!("pid {pid}"))
}

fn git_head() -> String {
    stdout_if_ok(
        Command::new("git")
            .current_dir(root())
            .args(["rev-parse", "HEAD"]),
    )
    .map(|head| head.trim().to_string())
    .unwrap_or_default()
}

/// The kept app `-- --install-only=<folder>` puts back, named by the commit it was built from instead of this checkout's. Given twice, the last one counts, as in the start.
fn kept_app_summary(start_args: &[String]) -> Option<String> {
    let folder = start_args
        .iter()
        .rev()
        .find_map(|arg| arg.strip_prefix("--install-only="))?;
    let commit = fs::read(Path::new(folder).join("gxserver/build-identity.json"))
        .ok()
        .and_then(|text| serde_json::from_slice::<serde_json::Value>(&text).ok())
        .and_then(|identity| identity["sourceRevision"].as_str().map(str::to_string));
    Some(match commit {
        Some(commit) => format!("kept app {commit} from {folder}"),
        None => format!("kept app from {folder}, which doesn't name its commit"),
    })
}

fn git_head_summary() -> String {
    stdout_if_ok(
        Command::new("git")
            .current_dir(root())
            .args(["log", "-1", "--format=%h %s"]),
    )
    .map(|line| {
        let line = line.trim();
        let (hash, subject) = line.split_once(' ').unwrap_or((line, ""));
        let subject: String = subject.chars().take(70).collect();
        format!("HEAD {hash} \"{subject}\"")
    })
    .unwrap_or_else(|| "HEAD".into())
}

/// Whether commits or edits landed while the build ran, so the app may hold some of them and not others.
fn tree_changed_during_build(head_before: &str, dirty_before: &[String]) -> Option<String> {
    let head_after = git_head();
    let dirty_after = dirty_build_inputs().unwrap_or_default();
    let new_edits: Vec<&String> = dirty_after
        .iter()
        .filter(|path| !dirty_before.contains(path))
        .collect();
    let mut notes = Vec::new();
    if head_after != head_before {
        notes.push("new commits landed during the build".to_string());
    }
    if !new_edits.is_empty() {
        let shown: Vec<&str> = new_edits.iter().take(5).map(|p| p.trim()).collect();
        notes.push(format!(
            "{} file(s) were edited during the build ({}{})",
            new_edits.len(),
            shown.join(", "),
            if new_edits.len() > 5 { ", ..." } else { "" }
        ));
    }
    (!notes.is_empty()).then(|| {
        format!(
            "{}; the app may include part of them, rebuild again to be sure.",
            notes.join(" and ")
        )
    })
}
