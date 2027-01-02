#[cfg(target_os = "macos")]
use std::{
    fs,
    path::{Path, PathBuf},
};
use std::{
    io::{Read, Write},
    process::{Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};

#[cfg(target_os = "macos")]
use crate::paths::get_gxserver_paths;
use crate::platform::shell::command_shell;

use super::*;

pub(crate) fn run_zmx_interaction_command(
    script: String,
    options: ZmxCommandOptions,
) -> ZmxEndpointResult<ZmxCommandResult> {
    let allow_stdout_truncation = options.allow_stdout_truncation;
    let result =
        run_zsh_script(script, options).map_err(ZmxEndpointError::DependencyUnavailable)?;
    if result.exit_code != 0 && !(allow_stdout_truncation && result.stdout_truncated) {
        let message = if !result.stderr.is_empty() {
            result.stderr.clone()
        } else if !result.stdout.is_empty() {
            result.stdout.clone()
        } else {
            format!(
                "zmx session interaction command exited {}",
                result.exit_code
            )
        };
        return Err(ZmxEndpointError::DependencyUnavailable(message));
    }
    Ok(result)
}

/// Whether a start may give the session a new token: its terminal is proven gone, and so is a
/// Native chat's host, which can outlive it and still holds the token it has. Processes that can't
/// be read count as running: a new token would cut off a host that is still there.
fn nothing_runs(alive: &Result<Option<&'static str>, ()>, host: Result<Option<u32>, ()>) -> bool {
    matches!((alive, host), (Ok(None), Ok(None)))
}

/// How long after the first look [`proven_stopped`] looks again. On Linux and a Mac a start is
/// answered before its terminal can be seen.
const SECOND_LOOK_AFTER: Duration = Duration::from_secs(2);

/// Whether neither the session's terminal nor its Native host runs: two looks inside its start
/// gate, so no start is under way between them. A look that can't tell says no.
///
/// BLOCKING, for a session whose starts are refused already (`may_start` of
/// [`run_zmx_start_command`]); without that it proves nothing about the next moment.
pub(crate) fn proven_stopped(session_name: &str) -> bool {
    let gate = zmx_start_gate(session_name);
    let _start_guard = gate.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    super::wait_for_pending_teardown(session_name);
    let stopped = || {
        matches!(super::session_daemon_alive_fallback(session_name), Ok(None))
            && super::endpoint::native_host_runs(session_name) == Some(false)
    };
    stopped() && {
        thread::sleep(SECOND_LOOK_AFTER);
        stopped()
    }
}

/// wmx's start waits up to 20 s for a slow first host (`START_READY_TIMEOUT` in
/// .dependencies/wmx/src/client.rs); cutting it off sooner failed starts that then succeeded.
#[cfg(not(target_os = "macos"))]
const ZMX_START_COMMAND_TIMEOUT_MS: u64 = 25_000;

#[cfg(not(target_os = "macos"))]
pub(crate) fn run_zmx_start_command(
    session_name: &str,
    _zmx_executable_path: &str,
    may_start: impl FnOnce() -> ZmxEndpointResult<()>,
    script: impl FnOnce(bool) -> ZmxEndpointResult<String>,
) -> ZmxEndpointResult<ZmxStartOutcome> {
    let gate = zmx_start_gate(session_name);
    let (_start_guard, _waited) = match gate.try_lock() {
        Ok(guard) => (guard, false),
        Err(_) => (
            gate.lock().unwrap_or_else(|poisoned| poisoned.into_inner()),
            true,
        ),
    };
    super::wait_for_pending_teardown(session_name);
    let alive = super::session_daemon_alive_fallback(session_name);
    if matches!(alive, Ok(Some(_))) {
        return Ok(zmx_start_observed_success());
    }
    may_start()?;
    let script = script(nothing_runs(
        &alive,
        super::endpoint::native_host_process(session_name),
    ))?;
    /*
    CDXC:Zmx 2026-09-01:
    Linux's start is a plain detached `zmx run`, so a zero exit means the
    command was accepted, NOT that the session is registered. Windows's
    `wmx start-encoded` waits until its own loopback `ping` succeeds
    (`START_READY_TIMEOUT` in .dependencies/wmx/src/client.rs), so exit 0
    already observed the session alive.
    */
    let options = ZmxCommandOptions {
        timeout_ms: Some(ZMX_START_COMMAND_TIMEOUT_MS),
        ..ZmxCommandOptions::default()
    };
    #[cfg(windows)]
    {
        // An external cleanup (or another process briefly holding `<key>.lock`) can cause a fast
        // start failure; retry briefly after cleanup releases the lock.
        const WMX_START_CONTENTION_RETRIES: usize = 2;
        const WMX_START_FAST_FAIL_THRESHOLD: Duration = Duration::from_secs(5);
        const WMX_START_RETRY_DELAY: Duration = Duration::from_millis(50);

        let mut attempt = 0usize;
        loop {
            let started_at = Instant::now();
            match run_zmx_interaction_command(script.clone(), options.clone()) {
                Ok(result) => {
                    return Ok(ZmxStartOutcome {
                        observed_alive: true,
                        result,
                    });
                }
                Err(error) => {
                    if matches!(
                        super::session_daemon_alive_fallback(session_name),
                        Ok(Some(_))
                    ) {
                        return Ok(zmx_start_observed_success());
                    }
                    if attempt >= WMX_START_CONTENTION_RETRIES
                        || started_at.elapsed() >= WMX_START_FAST_FAIL_THRESHOLD
                    {
                        return Err(error);
                    }
                    attempt += 1;
                    thread::sleep(WMX_START_RETRY_DELAY);
                }
            }
        }
    }
    #[cfg(not(windows))]
    run_zmx_interaction_command(script, options).map(|result| ZmxStartOutcome {
        observed_alive: false,
        result,
    })
}

/*
CDXC:Zmx 2026-08-07:
The macOS app and gxserver each have launchd/Background Task Management
lifecycles that may be replaced during a development rebuild. A detached zmx
daemon otherwise inherits gxserver's resource coalition, so macOS later kills
the terminal session while cleaning up the old gxserver job. Give every zmx
session its own launchd job whose long-lived shell supervisor remains active
until the exact zmx session disappears. The job runs /bin/zsh rather than an
executable inside Ghostex.app so an app-bundle replacement cannot re-associate
the session with the retiring app coalition.

The generated launch script is private and deletes itself as soon as launchd
starts it because startup text can contain user-authored terminal input and
the inherited terminal environment can contain secrets. The plist contains
only hashed identity and runtime paths.
*/
#[cfg(target_os = "macos")]
pub(crate) fn run_zmx_start_command(
    session_name: &str,
    zmx_executable_path: &str,
    may_start: impl FnOnce() -> ZmxEndpointResult<()>,
    script: impl FnOnce(bool) -> ZmxEndpointResult<String>,
) -> ZmxEndpointResult<ZmxStartOutcome> {
    let gate = zmx_start_gate(session_name);
    let (_start_guard, waited) = match gate.try_lock() {
        Ok(guard) => (guard, false),
        Err(_) => (
            gate.lock().unwrap_or_else(|poisoned| poisoned.into_inner()),
            true,
        ),
    };
    super::wait_for_pending_teardown(session_name);
    if waited && macos_zmx_session_exists(session_name, zmx_executable_path) {
        return Ok(zmx_start_observed_success());
    }
    let alive = super::session_daemon_alive_fallback(session_name);
    if matches!(alive, Ok(Some(_))) {
        return Ok(zmx_start_observed_success());
    }
    may_start()?;
    let script = script(nothing_runs(
        &alive,
        super::endpoint::native_host_process(session_name),
    ))?;
    let job = MacosZmxLaunchdJob::new(session_name)?;
    let foreground = script.contains(ZMX_DETACHED_RUN_ARGUMENTS)
        && current_zmx_supports_foreground(zmx_executable_path);
    job.prepare(
        &script,
        macos_zmx_bundle_identifier(Path::new(zmx_executable_path)).as_deref(),
        foreground,
    )?;

    let mut domain = MacosZmxLaunchdDomain::Gui;
    let bootstrap = job.bootstrap(domain);
    if !bootstrap.success {
        if macos_zmx_session_exists(session_name, zmx_executable_path) {
            job.remove_private_launch_script();
            return Ok(zmx_start_observed_success());
        }
        domain = macos_zmx_retry_domain(
            &job.launchctl(&["print", &job.domain_target(MacosZmxLaunchdDomain::Gui)]),
        );
        // Both labels go: launchd refuses a `gui/<uid>` bootstrap (error 5) while the same label
        // is still loaded in `user/<uid>` from a session started before the user logged in.
        for loaded in [MacosZmxLaunchdDomain::Gui, MacosZmxLaunchdDomain::User] {
            let _ = job.launchctl(&["bootout", &job.job_target(loaded)]);
        }
        let previous_run_ended = job.wait_until_unloaded();
        let retry = job.bootstrap(domain);
        if !retry.success {
            job.remove_private_launch_script();
            // CDXC:Notices 2026-11-06: a person reads this in the toast and the CLI (Q1410); launchctl's words go to the log.
            eprintln!(
                "[gxserver] zmx launchd bootstrap failed: {}",
                retry.message()
            );
            return Err(ZmxEndpointError::DependencyUnavailable(
                if previous_run_ended {
                    TERMINAL_START_REFUSED
                } else {
                    TERMINAL_PREVIOUS_RUN_STILL_ENDING
                }
                .to_string(),
            ));
        }
    }

    let kickstart = job.launchctl(&["kickstart", &job.job_target(domain)]);
    if !kickstart.success && !macos_zmx_session_exists(session_name, zmx_executable_path) {
        job.cleanup();
        eprintln!(
            "[gxserver] zmx launchd kickstart failed: {}",
            kickstart.message()
        );
        return Err(ZmxEndpointError::DependencyUnavailable(
            TERMINAL_START_REFUSED.to_string(),
        ));
    }

    /*
    CDXC:Zmx 2026-09-01:
    The zmx daemon needs roughly 100ms to register after `launchctl kickstart`,
    so the first existence check nearly always misses and a flat 100ms sleep
    then paid the whole interval before the check that would have succeeded
    much earlier. Back off in 10ms steps up to the old 100ms ceiling instead:
    a session that appears at ~100ms is now seen within ~10ms of appearing,
    while a genuinely slow start still settles onto the same coarse cadence and
    the overall deadline is unchanged.
    */
    let mut poll_backoff_ms: u64 = ZMX_START_POLL_BACKOFF_STEP_MS;
    let deadline = Instant::now() + Duration::from_millis(ZMX_LIFECYCLE_COMMAND_TIMEOUT_MS);
    while Instant::now() < deadline {
        if macos_zmx_session_exists(session_name, zmx_executable_path) {
            return Ok(zmx_start_observed_success());
        }
        thread::sleep(Duration::from_millis(poll_backoff_ms));
        poll_backoff_ms =
            (poll_backoff_ms + ZMX_START_POLL_BACKOFF_STEP_MS).min(ZMX_START_POLL_BACKOFF_MAX_MS);
    }

    let launch_log = fs::read_to_string(&job.log_path)
        .ok()
        .map(|text| text.trim().chars().rev().take(4_096).collect::<String>())
        .map(|text| text.chars().rev().collect::<String>())
        .filter(|text| !text.is_empty())
        .unwrap_or_else(|| "the per-session launch job produced no error output".to_string());
    job.cleanup();
    Err(ZmxEndpointError::DependencyUnavailable(format!(
        "zmx session did not become ready: {launch_log}"
    )))
}

#[cfg(windows)]
fn zmx_start_gate_key(session_name: &str) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(Sha256::digest(session_name.as_bytes()))
}

#[cfg(not(windows))]
fn zmx_start_gate_key(session_name: &str) -> String {
    session_name.to_string()
}

fn zmx_start_gate_by_key(key: &str) -> Arc<std::sync::Mutex<()>> {
    static GATES: std::sync::LazyLock<
        std::sync::Mutex<std::collections::HashMap<String, Arc<std::sync::Mutex<()>>>>,
    > = std::sync::LazyLock::new(Default::default);
    let mut gates = GATES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if gates.len() > 512 {
        gates.retain(|_, gate| Arc::strong_count(gate) > 1);
    }
    gates.entry(key.to_string()).or_default().clone()
}

/// CDXC:Zmx 2026-09-21 WHY: One session's launchd job shares a single script, plist, and label, and the script deletes itself on its first line. Two overlapping starts for the same session (a sidebar attach racing a chat wake) let one attempt's `rm` or cleanup remove the script the other's kickstart was about to exec, so launchd logged `/bin/zsh: can't open input file`, the session never registered, and the attach waited out the 5 s deadline and surfaced as HTTP 503 "Session attach unavailable". Starts for one session therefore run one at a time; a caller that had to wait first checks whether the winner already brought the session up.
fn zmx_start_gate(session_name: &str) -> Arc<std::sync::Mutex<()>> {
    zmx_start_gate_by_key(&zmx_start_gate_key(session_name))
}

/// Runs `work` under the per-session start gate for `key_hex` (`sha256(session_name)`) when no
/// start is currently in progress for that session. Returns `false` without running `work` if a
/// start already holds the gate.
#[cfg(windows)]
pub(super) fn with_wmx_session_gate(key_hex: &str, work: impl FnOnce()) -> bool {
    let gate = zmx_start_gate_by_key(key_hex);
    let Ok(_guard) = gate.try_lock() else {
        return false;
    };
    work();
    true
}

/// First readiness re-check delay, and the amount each further wait grows by.
#[cfg(target_os = "macos")]
const ZMX_START_POLL_BACKOFF_STEP_MS: u64 = 10;
/// The ceiling the readiness backoff settles on, matching the previous fixed
/// poll interval.
#[cfg(target_os = "macos")]
const ZMX_START_POLL_BACKOFF_MAX_MS: u64 = 100;

#[cfg(target_os = "macos")]
fn macos_zmx_session_exists(session_name: &str, zmx_executable_path: &str) -> bool {
    match super::unix_client::probe_session_info(session_name) {
        super::unix_client::SocketProbeOutcome::Alive(_) => return true,
        super::unix_client::SocketProbeOutcome::Missing
        | super::unix_client::SocketProbeOutcome::TimedOut
        | super::unix_client::SocketProbeOutcome::Unresponsive => return false,
        super::unix_client::SocketProbeOutcome::ProtocolMismatch => {
            // Already logged once in `unix_client`; fall back to `zmx list --short`.
        }
    }
    run_zmx_probe_script(
        build_zmx_exists_command(session_name, zmx_executable_path),
        ZmxCommandOptions {
            timeout_ms: Some(1_000),
            ..ZmxCommandOptions::default()
        },
    )
    .map(|result| result.exit_code == 0)
    .unwrap_or(false)
}

/// A successful start whose session this call SAW in `zmx list` or in the process list/lock,
/// so the caller may reuse that observation instead of probing again.
fn zmx_start_observed_success() -> ZmxStartOutcome {
    ZmxStartOutcome {
        observed_alive: true,
        result: ZmxCommandResult {
            exit_code: 0,
            stderr: String::new(),
            stdout: String::new(),
            stdout_truncated: false,
        },
    }
}

#[cfg(target_os = "macos")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MacosZmxLaunchdDomain {
    Gui,
    User,
}

#[cfg(target_os = "macos")]
impl MacosZmxLaunchdDomain {
    fn target(self, uid: u32) -> String {
        match self {
            Self::Gui => format!("gui/{uid}"),
            Self::User => format!("user/{uid}"),
        }
    }
}

#[cfg(target_os = "macos")]
struct MacosLaunchctlResult {
    success: bool,
    stderr: String,
    stdout: String,
}

#[cfg(target_os = "macos")]
impl MacosLaunchctlResult {
    fn message(&self) -> String {
        if !self.stderr.trim().is_empty() {
            self.stderr.trim().to_string()
        } else if !self.stdout.trim().is_empty() {
            self.stdout.trim().to_string()
        } else {
            "launchctl exited without an error message".to_string()
        }
    }
}

#[cfg(target_os = "macos")]
struct MacosZmxLaunchdJob {
    uid: u32,
    label: String,
    launch_script_path: PathBuf,
    log_path: PathBuf,
    plist_path: PathBuf,
    plist_path_string: String,
    socket_path: PathBuf,
}

#[cfg(target_os = "macos")]
impl MacosZmxLaunchdJob {
    fn new(session_name: &str) -> ZmxEndpointResult<Self> {
        let uid = unsafe { libc::getuid() };
        let key = macos_zmx_launchd_session_key(session_name);
        let prefix = ghostex_paths::launchd_label_prefix(
            crate::config::read_selected_local_api_port()
                .map_err(|error| ZmxEndpointError::DependencyUnavailable(error.to_string()))?,
        );
        let label = format!("{prefix}zmx.{key}");
        let runtime_dir = get_gxserver_paths(None).runtime_dir.join("zmx-launchd");
        fs::create_dir_all(&runtime_dir).map_err(|error| {
            ZmxEndpointError::DependencyUnavailable(format!(
                "create zmx launchd runtime directory failed: {error}"
            ))
        })?;
        let plist_path = runtime_dir.join(format!("{key}.plist"));
        let plist_path_string = plist_path.to_string_lossy().to_string();
        Ok(Self {
            uid,
            label,
            launch_script_path: runtime_dir.join(format!("{key}.sh")),
            log_path: runtime_dir.join(format!("{key}.log")),
            plist_path,
            plist_path_string,
            socket_path: macos_zmx_socket_path(session_name),
        })
    }

    fn domain_target(&self, domain: MacosZmxLaunchdDomain) -> String {
        domain.target(self.uid)
    }

    fn job_target(&self, domain: MacosZmxLaunchdDomain) -> String {
        format!("{}/{}", self.domain_target(domain), self.label)
    }

    fn bootstrap(&self, domain: MacosZmxLaunchdDomain) -> MacosLaunchctlResult {
        self.launchctl(&[
            "bootstrap",
            &self.domain_target(domain),
            &self.plist_path_string,
        ])
    }

    fn prepare(
        &self,
        start_script: &str,
        associated_bundle: Option<&str>,
        foreground: bool,
    ) -> ZmxEndpointResult<()> {
        let _ = fs::remove_file(&self.log_path);
        let environment_exports = macos_zmx_launchd_environment_exports();
        /*
        CDXC:Zmx 2026-11-08 WHY: macOS holds the first non-Apple program in this job responsible
        for everything the session runs, and Local Network checks need that process alive (GitHub
        #504). The forking start made it the `zmx run -d` starter, which exits ~10 ms later, so
        every program in every session got EHOSTUNREACH even with Ghostex Sessions allowed. The
        job's own zsh now execs `zmx run --foreground`, which becomes the daemon in place: the
        responsible process is the daemon, alive as long as the session, and the job ends with
        it, so no supervisor loop is needed. The plist still runs /bin/zsh (CDXC:Zmx 2026-08-07).
        A zmx without `foreground` in `zmx version` keeps the forking start below.
        */
        let supervisor_script = if foreground {
            format!(
                "#!/bin/zsh\n/bin/rm -f {}\n{}{}\n",
                shell_quote(&self.launch_script_path.to_string_lossy()),
                environment_exports,
                start_script.replace(ZMX_DETACHED_RUN_ARGUMENTS, ZMX_FOREGROUND_RUN_ARGUMENTS),
            )
        } else {
            self.forking_supervisor_script(start_script, &environment_exports)
        };
        write_private_macos_launchd_file(&self.launch_script_path, &supervisor_script)?;
        self.write_plist(associated_bundle)
    }

    /// The start for a zmx without `run --foreground`: a subshell starts the forking daemon and
    /// the job's zsh stays alive until the session's socket goes away.
    fn forking_supervisor_script(&self, start_script: &str, environment_exports: &str) -> String {
        format!(
            r#"#!/bin/zsh
/bin/rm -f {}
{}
(
{}
)
zmx_start_status=$?
if [ "$zmx_start_status" -ne 0 ]; then
  exit "$zmx_start_status"
fi
zmx_socket={}
zmx_absent_checks=0
zmodload zsh/zselect
while [ "$zmx_absent_checks" -lt 3 ]; do
  if [ ! -S "$zmx_socket" ]; then
    zmx_absent_checks=$((zmx_absent_checks + 1))
  else
    zmx_absent_checks=0
  fi
  zselect -t 200
done
"#,
            shell_quote(&self.launch_script_path.to_string_lossy()),
            environment_exports,
            start_script,
            shell_quote(&self.socket_path.to_string_lossy()),
        )
    }

    fn write_plist(&self, associated_bundle: Option<&str>) -> ZmxEndpointResult<()> {
        let plist = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>{label}</string>
  <key>ProgramArguments</key>
  <array>
    <string>/bin/zsh</string>
    <string>{launch_script}</string>
  </array>
  <key>RunAtLoad</key>
  <false/>
  <key>KeepAlive</key>
  <false/>
  <key>LimitLoadToSessionType</key>
  <array>
    <string>Aqua</string>
    <string>Background</string>
  </array>
  <key>ProcessType</key>
  <string>Interactive</string>
  <key>StandardOutPath</key>
  <string>{launch_log}</string>
  <key>StandardErrorPath</key>
  <string>{launch_log}</string>
{association}</dict>
</plist>
"#,
            association = associated_bundle
                .map(|bundle| format!(
                    "  <key>AssociatedBundleIdentifiers</key>\n  <array>\n    <string>{}</string>\n  </array>\n",
                    macos_launchd_xml_escape(bundle)
                ))
                .unwrap_or_default(),
            label = macos_launchd_xml_escape(&self.label),
            launch_script = macos_launchd_xml_escape(&self.launch_script_path.to_string_lossy()),
            launch_log = macos_launchd_xml_escape(&self.log_path.to_string_lossy()),
        );
        write_private_macos_launchd_file(&self.plist_path, &plist)
    }

    fn launchctl(&self, arguments: &[&str]) -> MacosLaunchctlResult {
        match Command::new("/bin/launchctl")
            .args(arguments)
            .stdin(Stdio::null())
            .output()
        {
            Ok(output) => MacosLaunchctlResult {
                success: output.status.success(),
                stderr: String::from_utf8_lossy(&output.stderr).to_string(),
                stdout: String::from_utf8_lossy(&output.stdout).to_string(),
            },
            Err(error) => MacosLaunchctlResult {
                success: false,
                stderr: error.to_string(),
                stdout: String::new(),
            },
        }
    }

    /// CDXC:Zmx 2026-11-09 WHY: `launchctl bootout` answers before launchd lets go of a job whose
    /// process is still exiting, and a bootstrap of the same label in that window fails with
    /// "5: Input/output error" (GitHub #522). Since the foreground start (#504) that process is the
    /// zmx daemon itself, which takes a moment to end its agent, so a wake right after a sleep (every
    /// `ghostex agents reload`) hit the window and was told macOS refused the login. Wait until the
    /// label is gone from both domains before bootstrapping it again; false when it never went.
    fn wait_until_unloaded(&self) -> bool {
        let deadline = Instant::now() + Duration::from_millis(MACOS_ZMX_PREVIOUS_RUN_END_WAIT_MS);
        loop {
            let loaded = [MacosZmxLaunchdDomain::Gui, MacosZmxLaunchdDomain::User]
                .into_iter()
                .any(|domain| self.launchctl(&["print", &self.job_target(domain)]).success);
            if !loaded {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            thread::sleep(Duration::from_millis(ZMX_START_POLL_BACKOFF_MAX_MS / 2));
        }
    }

    fn remove_private_launch_script(&self) {
        let _ = fs::remove_file(&self.launch_script_path);
    }

    fn cleanup(&self) {
        for domain in [MacosZmxLaunchdDomain::Gui, MacosZmxLaunchdDomain::User] {
            let _ = self.launchctl(&["bootout", &self.job_target(domain)]);
        }
        self.remove_private_launch_script();
        let _ = fs::remove_file(&self.plist_path);
        let _ = fs::remove_file(&self.log_path);
    }
}

/// CDXC:Zmx 2026-11-02 DECISION: User: "when the Mac is logged out, gxserver should still start sessions by falling back to the user's background launchd domain (`user/<uid>`). Keep `gui/<uid>` first. Fall back only when the gui domain is unavailable". The gui domain counts as unavailable when `launchctl print gui/<uid>` fails: no desktop login (bootstrap error 125), or a gxserver left in an ended login session ("141: Reentrancy avoided"). A `user/<uid>` job is still a zmx session's own launchd job, so the 2026-08-07 coalition and app-replacement reasons above hold; the user domain outlives both logout and the next login, and its jobs can read the login Keychain once the user is logged in.
/// What a person reads when macOS would not start a terminal's background job.
#[cfg(target_os = "macos")]
const TERMINAL_START_REFUSED: &str = "Ghostex couldn't start this terminal: macOS refused to start it from this login. Log out and back in, or restart Ghostex.";
/// What a person reads when the terminal's previous run still held its launchd job after the wait below.
#[cfg(target_os = "macos")]
const TERMINAL_PREVIOUS_RUN_STILL_ENDING: &str = "Ghostex couldn't start this terminal: its previous run was still ending after 10 seconds. Try again in a moment.";
/// How long a start waits for macOS to let go of the session's previous launchd job.
#[cfg(target_os = "macos")]
const MACOS_ZMX_PREVIOUS_RUN_END_WAIT_MS: u64 = 10_000;

#[cfg(target_os = "macos")]
fn macos_zmx_retry_domain(gui_domain_probe: &MacosLaunchctlResult) -> MacosZmxLaunchdDomain {
    if gui_domain_probe.success {
        MacosZmxLaunchdDomain::Gui
    } else {
        MacosZmxLaunchdDomain::User
    }
}

#[cfg(all(test, target_os = "macos"))]
mod macos_launchd_domain_tests {
    use super::*;

    fn probe(success: bool, stderr: &str) -> MacosLaunchctlResult {
        MacosLaunchctlResult {
            success,
            stderr: stderr.to_string(),
            stdout: String::new(),
        }
    }

    /// `<folder>/<bundle>/Contents/MacOS/<executable>` with an Info.plist naming `main` as the
    /// bundle's program.
    fn fake_bundle(folder: &Path, bundle: &str, executable: &str, main: &str, id: &str) -> PathBuf {
        let program = folder.join(bundle).join("Contents/MacOS").join(executable);
        fs::create_dir_all(program.parent().unwrap()).unwrap();
        fs::write(&program, "").unwrap();
        fs::write(
            folder.join(bundle).join("Contents/Info.plist"),
            format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<plist version=\"1.0\"><dict>\
                 <key>CFBundleExecutable</key><string>{main}</string>\
                 <key>CFBundleIdentifier</key><string>{id}</string></dict></plist>\n"
            ),
        )
        .unwrap();
        program
    }

    #[test]
    fn only_a_zmx_inside_its_bundle_names_the_bundle() {
        let folder = tempfile::tempdir().unwrap();
        fake_bundle(
            folder.path(),
            "GhostexSessions.app",
            "zmx",
            "zmx",
            "com.madda.ghostex.zmx",
        );
        fs::create_dir_all(folder.path().join("bin")).unwrap();
        let link = folder.path().join("bin/zmx");
        std::os::unix::fs::symlink("../GhostexSessions.app/Contents/MacOS/zmx", &link).unwrap();
        let loose = folder.path().join("zig-out/zmx");
        fs::create_dir_all(loose.parent().unwrap()).unwrap();
        fs::write(&loose, "").unwrap();
        assert_eq!(
            macos_zmx_bundle_identifier(&link).as_deref(),
            Some("com.madda.ghostex.zmx")
        );
        assert_eq!(macos_zmx_bundle_identifier(&loose), None);
        // A test server's bundle names its own identifier (CDXC:HelperNames 2026-11-21).
        let test = fake_bundle(
            folder.path(),
            "GhostexSessionsTest.app",
            "zmx",
            "zmx",
            "com.madda.ghostex.zmx.test",
        );
        assert_eq!(
            macos_zmx_bundle_identifier(&test).as_deref(),
            Some("com.madda.ghostex.zmx.test")
        );
        // A zmx that is a second program of another bundle is not that bundle to macOS.
        let helper = fake_bundle(
            folder.path(),
            "Other.app",
            "zmx",
            "Other",
            "com.example.other",
        );
        assert_eq!(macos_zmx_bundle_identifier(&helper), None);
        assert_eq!(
            macos_zmx_bundle_identifier(&folder.path().join("missing")),
            None
        );
    }

    #[test]
    fn domains_name_the_uid() {
        assert_eq!(MacosZmxLaunchdDomain::Gui.target(501), "gui/501");
        assert_eq!(MacosZmxLaunchdDomain::User.target(501), "user/501");
    }

    #[test]
    fn a_readable_gui_domain_keeps_the_retry_in_gui() {
        // The first bootstrap failed for another reason, such as the label still loaded in user/<uid>.
        assert_eq!(
            macos_zmx_retry_domain(&probe(true, "")),
            MacosZmxLaunchdDomain::Gui
        );
    }

    #[test]
    fn an_unavailable_gui_domain_falls_back_to_the_user_domain() {
        for stderr in [
            "Could not find domain for user gui: 501",
            "Bad request.\nDomain does not support specified action",
            "Bad request.\n141: Reentrancy avoided",
        ] {
            assert_eq!(
                macos_zmx_retry_domain(&probe(false, stderr)),
                MacosZmxLaunchdDomain::User,
                "{stderr}"
            );
        }
    }
}

/*
CDXC:Zmx 2026-09-03:
The supervisor script must not export gxserver's PATH into the session
(GitHub issue #118, nix-darwin). gxserver runs under launchd with the
synthesized tool PATH from the desktop app, while the supervisor's own
`/bin/zsh` has already run `/etc/zshenv` by the time these exports execute.
On nix-darwin that file sources `set-environment`, which sets the real PATH
and exports the guard `__NIX_DARWIN_SET_ENVIRONMENT_DONE=1`; re-exporting
gxserver's PATH afterwards replaced it, and the `-lic` / `-li` login shells
downstream saw the guard and never recomputed it. The user ended up with
Homebrew/volta/mise/asdf/nodenv directories they do not have and no
`claude`. The login shells own PATH exactly as they do under Terminal.app
(`/etc/zprofile` path_helper plus the user's profiles); every Ghostex
binary the scripts run (zmx, gxserver in the notify hook, the prompt-editor
wrapper) is referenced by absolute path, so nothing in a session needs the
daemon's PATH. Linux keeps forwarding PATH: there gxserver's PATH is
inherited, not synthesized, and `/etc/profile` recomputes it in the `-lc`
script shell.
*/
#[cfg(target_os = "macos")]
fn macos_zmx_launchd_environment_exports() -> String {
    let mut environment = build_gxserver_zmx_child_environment()
        .into_iter()
        .filter(|(key, _)| key != "PATH" && is_shell_environment_name(key))
        .collect::<Vec<_>>();
    environment.sort_by(|left, right| left.0.cmp(&right.0));
    environment
        .into_iter()
        .map(|(key, value)| format!("export {key}={}\n", shell_quote(&value)))
        .collect()
}

#[cfg(target_os = "macos")]
fn macos_zmx_socket_path(session_name: &str) -> PathBuf {
    zmx_session_socket_path(session_name)
}

#[cfg(target_os = "macos")]
fn is_shell_environment_name(value: &str) -> bool {
    let mut chars = value.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|char| char.is_ascii_alphanumeric() || char == '_')
}

#[cfg(target_os = "macos")]
fn macos_zmx_launchd_session_key(session_name: &str) -> String {
    let mut hash = 0xcbf29ce484222325_u64;
    for byte in session_name.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{hash:016x}")
}

/// The bundle identifier of the app bundle zmx runs from, `None` for a loose zmx (a source build).
///
/// CDXC:RemotePairing 2026-11-04 WHY: a session's launchd job runs `/bin/zsh`, not zmx (CDXC:Zmx 2026-08-07 above), and macOS asks for privacy access on behalf of a job's responsible code. TN3179 says a launchd agent that is not installed with SMAppService names its app with `AssociatedBundleIdentifiers`, so each session job names GhostexSessions.app, the bundle zmx runs as since it moved into one (package-macos-gxserver-bundles.sh), and the session's grants follow that bundle rather than each zmx build.
///
/// CDXC:HelperNames 2026-11-21 WHY: a test server (`cargo xtask test-server`) ran a loose source
/// zmx, so macOS named "zmx" in its prompts (an App Management block the user could not place) and
/// any grant it got was a stray row. Its zmx now runs as GhostexSessionsTest.app,
/// `com.madda.ghostex.zmx.test`, apart from the real Ghostex Sessions' approvals
/// (tooling/xtask/src/test_server.rs). The identifier is therefore read from the Info.plist of the
/// bundle zmx is the main executable of, whatever the bundle is called, instead of being fixed.
#[cfg(target_os = "macos")]
fn macos_zmx_bundle_identifier(zmx_executable: &Path) -> Option<String> {
    let zmx = fs::canonicalize(zmx_executable).ok()?;
    let contents = zmx
        .parent()
        .filter(|folder| folder.file_name() == Some("MacOS".as_ref()))?
        .parent()
        .filter(|folder| folder.file_name() == Some("Contents".as_ref()))?;
    contents
        .parent()
        .filter(|bundle| bundle.extension() == Some("app".as_ref()))?;
    // `plutil` reads XML and binary plists alike; one call for both keys.
    let output = crate::platform::process::background_command("/usr/bin/plutil")
        .args(["-convert", "json", "-o", "-"])
        .arg(contents.join("Info.plist"))
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let info: serde_json::Value = serde_json::from_slice(&output.stdout).ok()?;
    // Only the bundle's own program: a second program in Contents/MacOS is a loose tool to macOS.
    if info["CFBundleExecutable"].as_str()? != zmx.file_name()?.to_str()? {
        return None;
    }
    info["CFBundleIdentifier"]
        .as_str()
        .filter(|identifier| !identifier.is_empty())
        .map(str::to_string)
}

#[cfg(target_os = "macos")]
fn macos_launchd_xml_escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

#[cfg(target_os = "macos")]
fn write_private_macos_launchd_file(path: &Path, contents: &str) -> ZmxEndpointResult<()> {
    use std::os::unix::fs::OpenOptionsExt;

    let mut file = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)
        .map_err(|error| {
            ZmxEndpointError::DependencyUnavailable(format!(
                "write {} failed: {error}",
                path.display()
            ))
        })?;
    file.write_all(contents.as_bytes()).map_err(|error| {
        ZmxEndpointError::DependencyUnavailable(format!("write {} failed: {error}", path.display()))
    })
}

#[cfg(target_os = "macos")]
pub(crate) fn cleanup_macos_zmx_launchd_job(session_name: &str) {
    if let Ok(job) = MacosZmxLaunchdJob::new(session_name) {
        job.cleanup();
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ZmxShellProfileMode {
    /// Sources the user's login profile. Required whenever the script hands the
    /// user their own shell or runs user-authored terminal content.
    Login,
    /// Skips the login profile for bundled terminal controls and probe/snapshot
    /// pipelines that run the bundled zmx binary, `ps`, and shell builtins.
    Profileless,
}

pub(crate) fn run_zsh_script(
    script: String,
    options: ZmxCommandOptions,
) -> Result<ZmxCommandResult, String> {
    run_zsh_script_blocking(&script, options, ZmxShellProfileMode::Login)
}

/*
CDXC:Zmx 2026-09-01:
The probe/snapshot pipelines (`zmx list`, `zmx kill`, `ps -axo`) never need the
user's login profile, but they run on every presentation poll. Give them a
profile-free spawn instead.
*/
pub(crate) fn run_zmx_probe_script(
    script: String,
    options: ZmxCommandOptions,
) -> Result<ZmxCommandResult, String> {
    run_zsh_script_blocking(&script, options, ZmxShellProfileMode::Profileless)
}

/// `run_zmx_interaction_command`'s error contract on a profile-free spawn, for
/// controls and probes that only run the bundled zmx binary.
pub(crate) fn run_zmx_profileless_command(
    script: String,
    options: ZmxCommandOptions,
) -> ZmxEndpointResult<ZmxCommandResult> {
    let allow_stdout_truncation = options.allow_stdout_truncation;
    let result =
        run_zmx_probe_script(script, options).map_err(ZmxEndpointError::DependencyUnavailable)?;
    if result.exit_code != 0 && !(allow_stdout_truncation && result.stdout_truncated) {
        let message = if !result.stderr.is_empty() {
            result.stderr.clone()
        } else if !result.stdout.is_empty() {
            result.stdout.clone()
        } else {
            format!(
                "zmx session interaction command exited {}",
                result.exit_code
            )
        };
        return Err(ZmxEndpointError::DependencyUnavailable(message));
    }
    Ok(result)
}

fn run_zsh_script_blocking(
    script: &str,
    options: ZmxCommandOptions,
    profile_mode: ZmxShellProfileMode,
) -> Result<ZmxCommandResult, String> {
    #[cfg(windows)]
    if let Some(result) = super::scripts_windows::answer_in_process(script, &options) {
        return Ok(result);
    }
    let shell = command_shell();
    let shell_args = match profile_mode {
        ZmxShellProfileMode::Login => shell.script_args(script),
        ZmxShellProfileMode::Profileless => shell.profileless_script_args(script),
    };
    #[cfg(windows)]
    let (mut process, native_environment, native_flags) =
        match super::scripts_windows::process(script)? {
            Some(invocation) => invocation,
            None => {
                let mut command = Command::new(&shell.executable);
                command.args(shell_args);
                (
                    command,
                    std::collections::HashMap::new(),
                    crate::platform::process::hidden_console_flags(),
                )
            }
        };
    #[cfg(not(windows))]
    let mut process = {
        let mut command = Command::new(&shell.executable);
        command.args(shell_args);
        command
    };
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        process.creation_flags(native_flags);
    }
    #[cfg(not(windows))]
    let environment = build_gxserver_zmx_child_environment();
    #[cfg(windows)]
    let mut environment = build_gxserver_zmx_child_environment();
    #[cfg(windows)]
    environment.extend(native_environment);
    // The updater must either see the new host or wait for a retry. Other commands (including
    // typing into a live terminal) need no launch lock.
    #[cfg(windows)]
    let _launch = if matches!(
        process.get_args().next().and_then(|arg| arg.to_str()),
        Some("start" | "start-encoded")
    ) {
        ghostex_paths::windows_running_programs::starting_session()?
    } else {
        None
    };
    let mut child = process
        /*
        CDXC:ServerDaemon 2026-07-18:
        Command::envs does not remove inherited variables that are absent from
        the supplied map. Clear first so environment_keys_to_strip actually
        removes NO_COLOR and other host-process suppression/session values from
        interactive zmx terminals, then install the complete sanitized copy.
        */
        .env_clear()
        .envs(environment)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| error.to_string())?;
    /*
    CDXC:Zmx 2026-08-24:
    `zmx send` reads the payload from this pipe, so a failed or short write
    means the agent gets a truncated prompt or nothing at all while zmx still
    exits 0. Discarding the error here made gxserver report those sends as
    delivered. Report the write failure as a command failure instead, and kill
    the child first so a half-fed `zmx send` cannot submit the prefix it did
    receive.
    */
    if let Some(mut stdin) = child.stdin.take() {
        let input = options.stdin.clone().unwrap_or_default();
        if let Err(error) = stdin.write_all(input.as_bytes()) {
            drop(stdin);
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("writing zmx command stdin failed: {error}"));
        }
    }
    let terminate = Arc::new(AtomicBool::new(false));
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| "missing zmx stdout pipe".to_string())?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| "missing zmx stderr pipe".to_string())?;
    let stdout_limit = options
        .stdout_limit_bytes
        .unwrap_or(GXSERVER_ZMX_COMMAND_STDOUT_LIMIT_BYTES);
    let stderr_limit = options
        .stderr_limit_bytes
        .unwrap_or(GXSERVER_ZMX_COMMAND_STDERR_LIMIT_BYTES);
    let stdout_terminate = terminate.clone();
    let stderr_terminate = terminate.clone();
    let stdout_thread = thread::spawn(move || read_capped(stdout, stdout_limit, stdout_terminate));
    let stderr_thread = thread::spawn(move || read_capped(stderr, stderr_limit, stderr_terminate));

    let timeout = Duration::from_millis(
        options
            .timeout_ms
            .unwrap_or(ZMX_LIFECYCLE_COMMAND_TIMEOUT_MS),
    );
    let started = Instant::now();
    let mut timed_out = false;
    let mut terminate_started: Option<Instant> = None;
    loop {
        if let Some(status) = child.try_wait().map_err(|error| error.to_string())? {
            let (stdout, stdout_truncated) = stdout_thread
                .join()
                .map_err(|_| "zmx stdout reader panicked".to_string())?;
            let (stderr, stderr_truncated) = stderr_thread
                .join()
                .map_err(|_| "zmx stderr reader panicked".to_string())?;
            let mut exit_code = status.code().unwrap_or(1);
            if timed_out {
                exit_code = 124;
            } else if stdout_truncated || stderr_truncated {
                exit_code = 125;
            }
            let stderr_text = String::from_utf8_lossy(&stderr).trim().to_string();
            let stdout_text = String::from_utf8_lossy(&stdout).trim().to_string();
            let mut stderr_lines = Vec::new();
            if !stderr_text.is_empty() {
                stderr_lines.push(stderr_text);
            }
            if timed_out {
                stderr_lines.push(format!(
                    "zmx lifecycle command timed out after {}ms",
                    timeout.as_millis()
                ));
            }
            if stdout_truncated {
                stderr_lines.push(format!("zmx command stdout exceeded {stdout_limit} bytes"));
            }
            if stderr_truncated {
                stderr_lines.push(format!("zmx command stderr exceeded {stderr_limit} bytes"));
            }
            return Ok(ZmxCommandResult {
                exit_code,
                stderr: stderr_lines.join("\n"),
                stdout: stdout_text,
                stdout_truncated,
            });
        }
        let should_terminate = terminate.load(Ordering::SeqCst) || started.elapsed() >= timeout;
        if should_terminate {
            timed_out = timed_out || started.elapsed() >= timeout;
            if terminate_started.is_none() {
                terminate_started = Some(Instant::now());
                send_sigterm(&mut child);
            } else if terminate_started
                .map(|instant| instant.elapsed() >= Duration::from_millis(1_000))
                .unwrap_or(false)
            {
                let _ = child.kill();
            }
        }
        thread::sleep(Duration::from_millis(10));
    }
}

fn read_capped<R: Read>(
    mut reader: R,
    limit: usize,
    terminate: Arc<AtomicBool>,
) -> (Vec<u8>, bool) {
    let mut output = Vec::new();
    let mut truncated = false;
    let mut buffer = [0_u8; 8192];
    loop {
        let Ok(read) = reader.read(&mut buffer) else {
            break;
        };
        if read == 0 {
            break;
        }
        let remaining = limit.saturating_sub(output.len());
        if read > remaining {
            if remaining > 0 {
                output.extend_from_slice(&buffer[..remaining]);
            }
            truncated = true;
            terminate.store(true, Ordering::SeqCst);
            break;
        }
        output.extend_from_slice(&buffer[..read]);
    }
    (output, truncated)
}

fn send_sigterm(child: &mut std::process::Child) {
    #[cfg(unix)]
    unsafe {
        libc::kill(child.id() as i32, libc::SIGTERM);
    }
    #[cfg(not(unix))]
    {
        let _ = child.kill();
    }
}

#[cfg(test)]
mod renewal_tests {
    use super::nothing_runs;

    /// A new token cuts off whatever still holds the earlier one, a Native host for good.
    #[test]
    fn a_session_gets_new_keys_only_when_all_of_it_is_known_to_be_gone() {
        assert!(nothing_runs(&Ok(None), Ok(None)));
        assert!(!nothing_runs(&Ok(None), Err(())), "the host can't be told");
        assert!(
            !nothing_runs(&Err(()), Ok(None)),
            "the terminal can't be told"
        );
        assert!(!nothing_runs(&Ok(None), Ok(Some(7))));
        assert!(!nothing_runs(&Ok(Some("process")), Ok(None)));
    }
}
