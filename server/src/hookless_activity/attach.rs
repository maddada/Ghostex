//! `claude attach <job>` clients, which show a conversation Claude's daemon hosts and write no
//! session record of their own.
//!
//! CDXC:AgentHooks 2026-11-02 DECISION:
//! User, asked how to close the gaps that keep Claude's hooks installed: "Everything, including Windows". A conversation opened with `claude attach <job>` (or picked in `claude agents`, which attaches the same way) has no `<config>/sessions/<pid>.json` for the terminal's client, so the observer could not follow that pane. The client's command line names the job; its pane is found with the same pane walk as any `claude`, and the job folder `<config>/jobs/<job>/state.json` names the conversation. The observer then treats the client as a terminal parked on that job, so the daemon's `kind: bg` record for the job speaks for the pane exactly as it does for a parked `claude` (claude.rs), and the job's own `state` stands in while no such record is live.
//! SEE-ALSO: server/src/hookless_activity/claude.rs (`parkedJobId`), server/src/agent_hooks/claude_daemon.rs (the daemon's hooks, routed to the parked terminal).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::claude::{session_dirs, text, LiveRecord};

/// How often the process list is read while a `claude attach` client is tracked.
const SCAN_EVERY: Duration = Duration::from_secs(2);
/// Adaptive backoff intervals (in seconds) when the daemon hosts a job and an eligible
/// non-channel terminal pane exists, but no `claude attach` client is found. Resets immediately
/// when the hosted job set changes or a client appears. Capped well below `claude::FRESH_START`
/// (20s) so newly launched `claude attach` clients are always discovered as fresh starts rather
/// than baselines.
const EMPTY_SCAN_BACKOFF_SECS: &[u64] = &[2, 4, 8, 10];
/// Minimum interval between cached zmx/channel terminal-pane eligibility checks.
const ELIGIBILITY_CHECK_EVERY: Duration = Duration::from_secs(5);
/// Marks a record made up for an attach client, which is no new process on its conversation.
pub(super) const ATTACH_CLIENT: &str = "attachClient";

#[derive(Clone, Debug, PartialEq)]
struct Client {
    pid: u32,
    /// The `<id|name>` the client was given.
    target: String,
    /// When the client started, in ms since the epoch.
    started_at: i64,
}

#[derive(Default)]
pub(super) struct AttachClients {
    clients: Vec<Client>,
    scanned_at: Option<Instant>,
    /// Consecutive scans returning zero `claude attach` clients, driving empty-scan backoff.
    empty_scans: usize,
    /// Sorted hosted non-spare daemon job IDs from the previous pass; changes reset backoff.
    last_hosted_jobs: Vec<String>,
    /// Cached check of whether any non-channel Ghostex terminal pane exists on this server.
    has_non_acp_pane: Option<(Instant, bool)>,
}

fn is_hosted_daemon_job(record: &Value) -> Option<String> {
    if record["kind"] != "bg" || record["spare"].as_bool() == Some(true) {
        return None;
    }
    text(record, "jobId")
}

fn pane_from_zmx_name(name: &str) -> Option<(&str, &str)> {
    let mut parts = name.split('-');
    let (Some(_server), Some(project), Some(session), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return None;
    };
    (project.starts_with('P') && session.starts_with('G')).then_some((project, session))
}

impl AttachClients {
    fn has_eligible_hookless_pane(&mut self) -> bool {
        if let Some((checked_at, eligible)) = self.has_non_acp_pane {
            if checked_at.elapsed() < ELIGIBILITY_CHECK_EVERY {
                return eligible;
            }
        }
        let eligible = match crate::zmx::read_cached_zmx_existing_session_names() {
            Ok(names) => names.iter().any(|name| {
                let Some((project, session)) = pane_from_zmx_name(name) else {
                    return false;
                };
                crate::pi_chat_channel::live(project, session).is_none()
            }),
            // Conservative fallback if zmx listing is temporarily unreadable.
            Err(_) => true,
        };
        self.has_non_acp_pane = Some((Instant::now(), eligible));
        eligible
    }

    fn scan_interval(&self) -> Duration {
        if !self.clients.is_empty() {
            return SCAN_EVERY;
        }
        let idx = self
            .empty_scans
            .min(EMPTY_SCAN_BACKOFF_SECS.len().saturating_sub(1));
        Duration::from_secs(EMPTY_SCAN_BACKOFF_SECS[idx])
    }

    /// One interactive record parked on its job for each live `claude attach` client. The process
    /// list is read only while Claude's daemon hosts a non-spare job (or a client was already
    /// seen) AND an eligible non-ACP terminal pane exists, with adaptive backoff when empty.
    pub(super) fn records(&mut self, home: &Path, live: &[LiveRecord]) -> Vec<LiveRecord> {
        let mut hosted_jobs: Vec<String> = live
            .iter()
            .filter_map(|live| is_hosted_daemon_job(&live.record))
            .collect();
        hosted_jobs.sort();
        hosted_jobs.dedup();
        let daemon_runs = !hosted_jobs.is_empty();
        if !daemon_runs && self.clients.is_empty() {
            self.empty_scans = 0;
            self.last_hosted_jobs.clear();
            return Vec::new();
        }
        if hosted_jobs != self.last_hosted_jobs {
            self.last_hosted_jobs = hosted_jobs;
            self.empty_scans = 0;
            self.has_non_acp_pane = None;
        }
        if self.clients.is_empty() && !self.has_eligible_hookless_pane() {
            self.empty_scans = 0;
            return Vec::new();
        }
        let interval = self.scan_interval();
        if self.scanned_at.is_none_or(|at| at.elapsed() >= interval) {
            self.clients = list_attach_clients();
            self.scanned_at = Some(Instant::now());
            if self.clients.is_empty() {
                self.empty_scans = self.empty_scans.saturating_add(1);
            } else {
                self.empty_scans = 0;
            }
        }
        if self.clients.is_empty() {
            return Vec::new();
        }
        let config_dirs: Vec<PathBuf> = session_dirs(home)
            .iter()
            .filter_map(|dir| dir.parent().map(Path::to_path_buf))
            .collect();
        let hosted: HashMap<String, &Value> = live
            .iter()
            .filter_map(|live| Some((is_hosted_daemon_job(&live.record)?, &live.record)))
            .collect();
        self.clients
            .iter()
            .filter_map(|client| {
                let (config_dir, job, state) = find_job(&config_dirs, &client.target, &hosted)?;
                Some(LiveRecord {
                    record: client_record(client, &job, &state),
                    config_dir,
                })
            })
            .collect()
    }
}

/// The record a `claude` parked on `job` would write.
fn client_record(client: &Client, job: &str, state: &Value) -> Value {
    // The job's own word on where it stands, for when no daemon record for it is live.
    let (status, waiting_for) = match state["state"].as_str() {
        Some("working") => ("busy", None),
        Some("blocked") => ("waiting", Some("input needed")),
        _ => ("idle", None),
    };
    json!({
        "pid": client.pid,
        "kind": "interactive",
        "parkedJobId": job,
        "sessionId": text(state, "sessionId"),
        "cwd": text(state, "cwd"),
        "status": status,
        "waitingFor": waiting_for,
        "startedAt": client.started_at,
        ATTACH_CLIENT: true,
    })
}

/// The job a client's `<id|name>` names: a job folder, a conversation id or its start, else a job
/// name (Claude takes part of one too). A job the daemon hosts right now wins a tie.
fn find_job(
    config_dirs: &[PathBuf],
    target: &str,
    hosted: &HashMap<String, &Value>,
) -> Option<(PathBuf, String, Value)> {
    let mut named = Vec::new();
    for config_dir in config_dirs {
        let Ok(entries) = std::fs::read_dir(config_dir.join("jobs")) else {
            continue;
        };
        for entry in entries.flatten() {
            let job = entry.file_name().to_string_lossy().into_owned();
            let Some(state) = std::fs::read_to_string(entry.path().join("state.json"))
                .ok()
                .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
            else {
                continue;
            };
            let conversation = text(&state, "sessionId").unwrap_or_default();
            if job == target || (!conversation.is_empty() && conversation.starts_with(target)) {
                return Some((config_dir.clone(), job, state));
            }
            let name = text(&state, "name").unwrap_or_default().to_lowercase();
            let wanted = target.to_lowercase();
            if !wanted.is_empty() && name.contains(&wanted) {
                named.push((
                    name == wanted,
                    hosted.contains_key(&job),
                    config_dir.clone(),
                    job,
                    state,
                ));
            }
        }
    }
    named.sort_by_key(|(exact, live, ..)| (!*exact, !*live));
    named
        .into_iter()
        .next()
        .map(|(_, _, config_dir, job, state)| (config_dir, job, state))
}

/// Every running `claude attach <id|name>` on macOS, read directly from the kernel process table
/// instead of spawning `/bin/ps` every 2 seconds.
#[cfg(target_os = "macos")]
fn list_attach_clients() -> Vec<Client> {
    crate::zmx::process_table_macos::claude_processes()
        .into_iter()
        .filter_map(|(pid, started_at, argv)| {
            let target = attach_target(argv.iter().skip(1).map(String::as_str))?;
            Some(Client {
                pid,
                target,
                started_at,
            })
        })
        .collect()
}

/// Every running `claude attach <id|name>` on Linux, read through the shared short-TTL `/proc`
/// snapshot without spawning `/bin/ps` or repeating full `/proc` walks.
#[cfg(target_os = "linux")]
fn list_attach_clients() -> Vec<Client> {
    let Some(snapshot) = crate::proc_snapshot_linux::snapshot_cached() else {
        return Vec::new();
    };
    let uid = crate::proc_snapshot_linux::current_uid();
    let boot_time_secs = crate::proc_snapshot_linux::boot_time_secs().unwrap_or(0) as i64;
    let ticks_per_sec = crate::proc_snapshot_linux::clock_ticks_per_sec().unwrap_or(1) as i64;
    let mut clients = Vec::new();
    for entry in snapshot.entries().values() {
        if entry.uid != Some(uid) {
            continue;
        }
        let Some(cmdline) = snapshot.cmdline_bytes(entry.pid) else {
            continue;
        };
        let mut parts = cmdline.split(|byte| *byte == 0).filter(|s| !s.is_empty());
        let Some(program) = parts.next() else {
            continue;
        };
        let basename = match program.iter().rposition(|byte| *byte == b'/') {
            Some(pos) => &program[pos + 1..],
            None => program,
        };
        if basename != b"claude" {
            continue;
        }
        let args: Vec<String> = parts
            .map(|part| String::from_utf8_lossy(part).into_owned())
            .collect();
        let Some(target) = attach_target(args.iter().map(String::as_str)) else {
            continue;
        };
        let started_at = entry
            .stat
            .start_ticks
            .map(|start_ticks| {
                boot_time_secs.saturating_mul(1000).saturating_add(
                    ((i128::from(start_ticks) * 1000) / i128::from(ticks_per_sec)) as i64,
                )
            })
            .unwrap_or_else(|| chrono::Utc::now().timestamp_millis());
        clients.push(Client {
            pid: entry.pid,
            target,
            started_at,
        });
    }
    clients
}

/// Every running `claude attach <id|name>` on other Unix systems.
#[cfg(all(unix, not(any(target_os = "macos", target_os = "linux"))))]
fn list_attach_clients() -> Vec<Client> {
    let Ok(output) = std::process::Command::new("/bin/ps")
        .args(["-A", "-o", "pid=,etime=,command="])
        .env("LC_ALL", "C")
        .output()
    else {
        return Vec::new();
    };
    let now = chrono::Utc::now().timestamp_millis();
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| parse_ps_line(line, now))
        .collect()
}

/// Every running `claude attach <id|name>` on native Windows: each `claude.exe`'s command line,
/// read the way the wmx pane walk reads its host's (agent_hooks/wmx_pane.rs).
#[cfg(windows)]
fn list_attach_clients() -> Vec<Client> {
    crate::agent_hooks::claude_processes()
        .into_iter()
        .filter_map(|(pid, started_at, command_line)| {
            parse_command_line(pid, started_at, &command_line)
        })
        .collect()
}

#[cfg(not(any(unix, windows)))]
fn list_attach_clients() -> Vec<Client> {
    Vec::new()
}

/// `<pid> <elapsed> <command…>` as `ps -o pid=,etime=,command=` prints it.
#[cfg_attr(
    not(any(all(unix, not(any(target_os = "macos", target_os = "linux"))), test)),
    allow(dead_code)
)]
fn parse_ps_line(line: &str, now: i64) -> Option<Client> {
    let mut words = line.split_whitespace();
    let pid = words.next()?.parse::<u32>().ok()?;
    let elapsed = elapsed_ms(words.next()?)?;
    let program = words.next()?;
    if Path::new(program).file_name()?.to_str()? != "claude" {
        return None;
    }
    let target = attach_target(words)?;
    Some(Client {
        pid,
        target,
        started_at: now - elapsed,
    })
}

/// A Windows command line, `"C:\…\claude.exe" attach <id|name>` (the program quoted or not, any
/// case of `.exe`).
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
fn parse_command_line(pid: u32, started_at: i64, command_line: &str) -> Option<Client> {
    let line = command_line.trim_start();
    let (program, arguments) = match line.strip_prefix('"') {
        Some(quoted) => quoted.split_once('"')?,
        None => line.split_once(char::is_whitespace)?,
    };
    let program = program.rsplit(['\\', '/']).next()?.to_ascii_lowercase();
    if program.strip_suffix(".exe").unwrap_or(&program) != "claude" {
        return None;
    }
    let target = attach_target(arguments.split_whitespace())?;
    Some(Client {
        pid,
        target,
        started_at,
    })
}

/// The `<id|name>` of `claude [flags…] attach <id|name>`: a name with spaces arrives as several
/// words; flags are not part of it.
///
/// CDXC:AgentHooks 2026-11-11 WHY:
/// A Ghostex pane's `claude attach f4a34329` ran as `claude.exe --dangerously-skip-permissions attach f4a34329` on Windows on 2026-11-11, so flags may stand before the subcommand.
fn attach_target<'a>(mut words: impl Iterator<Item = &'a str>) -> Option<String> {
    if words.find(|word| !word.starts_with('-'))? != "attach" {
        return None;
    }
    // A quoted name keeps its spaces; the quotes on a Windows command line are not the name's.
    let target = words
        .map(|word| word.trim_matches('"'))
        .filter(|word| !word.is_empty() && !word.starts_with('-'))
        .collect::<Vec<_>>()
        .join(" ");
    (!target.is_empty()).then_some(target)
}

/// `[[dd-]hh:]mm:ss` in milliseconds.
#[cfg_attr(
    not(any(all(unix, not(any(target_os = "macos", target_os = "linux"))), test)),
    allow(dead_code)
)]
fn elapsed_ms(etime: &str) -> Option<i64> {
    let (days, clock) = match etime.split_once('-') {
        Some((days, clock)) => (days.parse::<i64>().ok()?, clock),
        None => (0, etime),
    };
    let mut seconds = 0_i64;
    for part in clock.split(':') {
        seconds = seconds * 60 + part.parse::<i64>().ok()?;
    }
    Some((days * 86_400 + seconds) * 1000)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_attach_client_is_read_off_the_process_list() {
        let now = 1_000_000_000;
        assert_eq!(
            parse_ps_line(" 4242   01:05 claude attach 3f2a9c1e", now),
            Some(Client {
                pid: 4242,
                target: "3f2a9c1e".to_string(),
                started_at: now - 65_000,
            })
        );
        assert_eq!(
            parse_ps_line(
                "17 1-02:00:00 /Users/x/.local/bin/claude attach my job",
                now
            )
            .map(|client| (client.target, client.started_at)),
            Some(("my job".to_string(), now - 93_600_000))
        );
        assert_eq!(parse_ps_line("18 00:01 claude --resume abc", now), None);
        assert_eq!(parse_ps_line("19 00:01 claude attach", now), None);
        assert_eq!(parse_ps_line("20 00:01 vim attach notes", now), None);
    }

    #[test]
    fn the_target_names_a_job_folder_a_conversation_or_a_name() {
        let dir = std::env::temp_dir().join(format!("gx-attach-{}", uuid::Uuid::new_v4()));
        let write = |job: &str, state: Value| {
            let folder = dir.join("jobs").join(job);
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(folder.join("state.json"), state.to_string()).unwrap();
        };
        write(
            "3f2a9c1e",
            json!({"sessionId": "3f2a9c1e-1111-4222-8333-444455556666", "name": "fix the build", "state": "working", "cwd": "/w"}),
        );
        write(
            "9b8c7d6e",
            json!({"sessionId": "9b8c7d6e-1111-4222-8333-444455556666", "name": "write docs", "state": "blocked"}),
        );
        let dirs = [dir.clone()];
        let hosted = HashMap::new();
        let job = |target: &str| find_job(&dirs, target, &hosted).map(|(_, job, _)| job);
        assert_eq!(job("3f2a9c1e").as_deref(), Some("3f2a9c1e"));
        assert_eq!(job("9b8c7d6e-1111").as_deref(), Some("9b8c7d6e"));
        assert_eq!(job("docs").as_deref(), Some("9b8c7d6e"));
        assert_eq!(job("nothing like it"), None);

        let (_, job, state) = find_job(&dirs, "write docs", &hosted).unwrap();
        let client = Client {
            pid: 7,
            target: "write docs".to_string(),
            started_at: 5,
        };
        let record = client_record(&client, &job, &state);
        assert_eq!(record["parkedJobId"], "9b8c7d6e");
        assert_eq!(record["sessionId"], "9b8c7d6e-1111-4222-8333-444455556666");
        assert_eq!(record["status"], "waiting");
        assert_eq!(record["kind"], "interactive");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
