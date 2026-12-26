//! This computer's background Executor: started from a folder that stays, and restarted when the
//! folder it runs in is gone, never under a call.
//!
//! CDXC:Connectors 2026-12-26 WHY:
//! `executor serve --service` moves into the HOME of whichever client started it (its `process.chdir(homedir())`, 2.0.0-beta.89) and keeps that HOME. Every local client Ghostex runs has a temporary HOME (`local::isolate`), deleted when the client ends, so a server such a client started was left in a deleted folder and couldn't save an app any more (HTTP 503, SourceError). A fixed working folder alone doesn't help. So Ghostex starts the server itself, before any client can, with a HOME of its own that stays.
//! SEE-ALSO: relay.rs (`server`), agent.rs (`enter`, `note_pause`), cli.rs (`run_json`).

use std::collections::HashMap;
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use super::local::Choice;
use super::{cli, local};
use crate::managed_tools::run::{output_within, Unfinished};

/// A first start creates Executor's databases, which took 12 seconds on a fast computer.
const START_WITHIN: Duration = Duration::from_secs(60);
const CONNECT_WITHIN: Duration = Duration::from_millis(500);
/// How long Executor keeps a paused step waiting for its answer.
const PAUSE_KEPT_FOR: Duration = Duration::from_secs(15 * 60);
/// After a restart that failed or didn't help, the next one waits this long.
const RESTART_AGAIN_AFTER: Duration = Duration::from_secs(10 * 60);

struct State {
    /// Calls and reads running now.
    running: usize,
    /// Steps waiting for the user's answer, by Executor's request id: they live in the server's
    /// memory, so a restart would lose them.
    paused: Option<HashMap<String, Instant>>,
    /// The server is being started or restarted; new calls wait for it.
    changing: bool,
    restarted_at: Option<Instant>,
}

static STATE: Mutex<State> = Mutex::new(State {
    running: 0,
    paused: None,
    changing: false,
    restarted_at: None,
});
static CHANGED: Condvar = Condvar::new();

fn state() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// One call or read of the local Executor; the server isn't restarted while any is held.
pub(super) struct InCall(());

impl Drop for InCall {
    fn drop(&mut self) {
        state().running -= 1;
    }
}

/// Ends `changing` even when the start panics, so calls never wait forever.
struct Changing;

impl Drop for Changing {
    fn drop(&mut self) {
        state().changing = false;
        CHANGED.notify_all();
    }
}

#[derive(serde::Deserialize)]
struct Registration {
    id: String,
    pid: u32,
}

/// The server Executor has on record. Its password is in the same file and is not read.
fn registration() -> Option<Registration> {
    // Refuses a record that isn't a plain, small file before it is opened.
    local::check_service(false).ok()?;
    let file = std::fs::File::open(local::directory().ok()?.join("server.json")).ok()?;
    serde_json::from_reader(file).ok()
}

/// Names the server now on record, so a relay knows when it talks to another one.
pub(super) fn server() -> Option<String> {
    registration().map(|server| format!("{}:{}", server.pid, server.id))
}

/// The pid of the running server. The record outlives a crash or a power cut and its pid can then
/// belong to another program, so the port has to answer too.
fn running_pid() -> Option<u32> {
    let pid = registration()?.pid;
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, local::PORT));
    (crate::platform::process::process_is_alive(pid)
        && TcpStream::connect_timeout(&address, CONNECT_WITHIN).is_ok())
    .then_some(pid)
}

fn state_file(name: &str) -> PathBuf {
    crate::paths::get_gxserver_paths(None)
        .root_dir
        .join("connectors")
        .join(name)
}

/// Its time says when a step last paused, so a gxserver that restarts still leaves the server
/// alone while a connected computer may hold that step's card.
fn pause_mark() -> PathBuf {
    state_file("executor-paused")
}

/// The steps paused now; at first, the one an earlier gxserver may have left.
fn paused_before() -> HashMap<String, Instant> {
    let since = std::fs::metadata(pause_mark())
        .and_then(|mark| mark.modified())
        .ok()
        .and_then(|at| SystemTime::now().duration_since(at).ok())
        .filter(|age| *age < PAUSE_KEPT_FOR)
        .and_then(|age| Instant::now().checked_sub(age));
    since
        .map(|since| (String::new(), since))
        .into_iter()
        .collect()
}

/// The server's own HOME: empty like a client's, so no hosted sign-in is found there, but kept.
fn lasting_home() -> Result<PathBuf, String> {
    let home = state_file("executor-home");
    std::fs::create_dir_all(&home)
        .map_err(|error| format!("Couldn't create the local Executor's folder: {error}"))?;
    Ok(home)
}

/// `executor service start` or `restart`, from the lasting folder.
fn run(executable: &Path, action: &str) -> Result<(), String> {
    local::check_service(false)?;
    let mut command = cli::command(executable, None);
    local::isolate_in(&mut command, &lasting_home()?)?;
    command.args(["service", action]);
    match output_within(command, START_WITHIN) {
        Ok(output) if output.status.success() => Ok(()),
        Ok(output) => {
            let said = output.stderr.trim();
            Err(format!("The local Executor couldn't start. {said}")
                .trim_end()
                .to_string())
        }
        Err(Unfinished::TimedOut(_)) => {
            Err("The local Executor didn't start within a minute.".to_string())
        }
        Err(Unfinished::Start) => Err("The Executor CLI couldn't be started.".to_string()),
    }
}

/// Makes sure the local server runs, then counts one call until the answer is dropped. Every use
/// of the local Executor starts here.
///
/// CDXC:Connectors 2026-12-26 DECISION:
/// User ("Do it" on the suggestion that Executor can't save apps): an Executor already running from a deleted folder is noticed and restarted at a moment when no call runs. A step paused on an approval card counts as a running call. Ghostex can't see calls other programs make to the same Executor.
pub(super) fn enter(executable: &Path) -> Result<InCall, String> {
    enter_with(executable, true)
}

/// [`enter`] for the answer to a paused step, which a restart would lose.
pub(super) fn enter_to_resume(executable: &Path) -> Result<InCall, String> {
    enter_with(executable, false)
}

fn enter_with(executable: &Path, may_repair: bool) -> Result<InCall, String> {
    let mut started = false;
    loop {
        // A queued call may still hold a snapshot from before the owner switched.
        if !matches!(local::choice(), Choice::Pinned | Choice::Legacy) {
            return Err("The Executor choice changed. Check its status again.".to_string());
        }
        let pid = running_pid();
        let gone =
            pid.is_some_and(|pid| crate::zmx::process_context::working_folder_gone(pid.into()));
        let mut now = state();
        if now.changing {
            while now.changing {
                now = CHANGED.wait(now).unwrap_or_else(PoisonError::into_inner);
            }
            continue;
        }
        if pid.is_some() && !gone {
            now.restarted_at = None;
        }
        let action = if pid.is_none() && !started {
            "start"
        } else if may_repair && gone && now.idle() && now.may_restart() {
            now.restarted_at = Some(Instant::now());
            "restart"
        } else {
            now.running += 1;
            return Ok(InCall(()));
        };
        now.changing = true;
        drop(now);
        let _changing = Changing;
        let result = run(executable, action);
        // A restart that failed doesn't fail this call: a server that still runs can serve it, and
        // one that stopped is started on the next turn.
        if action == "start" {
            started = true;
            result?;
        }
    }
}

impl State {
    fn paused(&mut self) -> &mut HashMap<String, Instant> {
        self.paused.get_or_insert_with(paused_before)
    }

    fn idle(&mut self) -> bool {
        let paused = self.paused();
        paused.retain(|_, since| since.elapsed() < PAUSE_KEPT_FOR);
        let none_paused = paused.is_empty();
        self.running == 0 && none_paused
    }

    fn may_restart(&self) -> bool {
        self.restarted_at
            .is_none_or(|at| at.elapsed() >= RESTART_AGAIN_AFTER)
    }
}

/// A step waits for the user's answer. Call it while the call that paused is still held.
pub(super) fn note_pause(request_id: &str) {
    let mut now = state();
    now.paused().insert(request_id.to_string(), Instant::now());
    let _ = std::fs::write(pause_mark(), "");
}

/// The step's answer reached Executor.
pub(super) fn forget_pause(request_id: &str) {
    let mut now = state();
    now.paused().remove(request_id);
    if now.paused().is_empty() {
        let _ = std::fs::remove_file(pause_mark());
    }
}
