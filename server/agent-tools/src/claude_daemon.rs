//! Resolves which Ghostex chat currently owns a Claude Code background-daemon conversation.
//!
//! CDXC:Connectors 2026-12-28 WHY:
//! Claude Code hosts background conversations (`/bg`, `claude --bg`, parked agents-view sessions)
//! in its per-account daemon (`claude daemon run`), which keeps the environment from when the
//! daemon started (see `server/src/agent_hooks/claude_daemon.rs`). Inside a daemon job, helpers
//! resolve the live Ghostex terminal attached to that job (`parkedJobId` in
//! `<config>/sessions/*.json` or a live `claude attach` client in the same `CLAUDE_CONFIG_DIR`)
//! through its `zmx`/`wmx` pane ancestry, and refuse when no single Ghostex chat is attached.
//! SEE-ALSO: server/src/agent_hooks/claude_daemon.rs, server/src/agent_hooks/ancestor_session.rs,
//! server/src/hookless_activity/attach.rs.

use std::collections::{BTreeMap, HashSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde_json::Value;

#[path = "claude_daemon_os.rs"]
mod os;

#[cfg(test)]
#[path = "claude_daemon_tests.rs"]
mod tests;

/// Whether the current process runs inside Claude Code's background daemon.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HostedContext {
    /// Not running inside Claude's background daemon; normal session env applies.
    NotDaemonHosted,
    /// Running inside a specific Claude daemon job (`<config_dir>/jobs/<job>`).
    DaemonJob { config_dir: PathBuf, job: String },
    /// Running inside Claude's background daemon (or marked `CLAUDE_CODE_SESSION_KIND=bg`),
    /// without a job id we can trace to an attached terminal.
    DaemonUnknownJob,
}

/// The single Ghostex chat proven to be attached to a Claude daemon job.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AttachedSession {
    pub server_id: String,
    pub project_id: String,
    pub session_id: String,
    pub viewer_pid: u32,
    pub base_url: Option<String>,
    pub auth_token_file: Option<PathBuf>,
    pub ghostex_home: Option<PathBuf>,
    pub dev_port: Option<String>,
    pub session_token: Option<String>,
}

impl AttachedSession {
    pub fn global_ref(&self) -> String {
        format!("{}:{}:{}", self.server_id, self.project_id, self.session_id)
    }

    pub fn zmx_name(&self) -> String {
        format!("{}-{}-{}", self.server_id, self.project_id, self.session_id)
    }

    pub fn key(&self) -> (String, String, String) {
        (
            self.server_id.clone(),
            self.project_id.clone(),
            self.session_id.clone(),
        )
    }
}

/// Outcome of resolving which Ghostex chat owns a daemon-hosted Claude conversation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DaemonResolution {
    NotDaemonHosted,
    Attached(AttachedSession),
    Unattached {
        job: Option<String>,
        /// A live `bg` session record exists and is not marked `unwatched` or `spare`, yet no
        /// verifiable attached terminal could be identified (e.g. Agents View switched across
        /// jobs without writing a viewer record).
        watched_unknown_viewer: bool,
    },
    OutsideGhostex {
        job: String,
    },
    Ambiguous {
        job: String,
        viewer_count: usize,
    },
}

impl DaemonResolution {
    /// Clear, plain-language refusal when a daemon-hosted call cannot be attributed to a single
    /// Ghostex chat; `None` when not daemon-hosted or cleanly attached.
    pub fn refusal_message(&self) -> Option<String> {
        match self {
            DaemonResolution::NotDaemonHosted | DaemonResolution::Attached(_) => None,
            DaemonResolution::Unattached {
                job: Some(job),
                watched_unknown_viewer: true,
            } => Some(format!(
                "Ghostex can't tell which chat this background Claude session is open in, so it refused the request. Open it directly in a Ghostex chat with `claude attach {job}` and try again."
            )),
            DaemonResolution::Unattached {
                job: Some(job),
                watched_unknown_viewer: false,
            } => Some(format!(
                "This background Claude chat isn't open in any Ghostex chat right now, so it refused the request. Open it in a Ghostex chat with `claude attach {job}` and try again."
            )),
            DaemonResolution::Unattached { job: None, .. } => Some(
                "Ghostex can't tell which chat this background Claude session belongs to, so it refused the request. Open it directly in a Ghostex chat with `claude attach <id>` and try again."
                    .to_string(),
            ),
            DaemonResolution::OutsideGhostex { job } => Some(format!(
                "This background Claude chat is open outside Ghostex, so Ghostex tools and connectors can't run here. Open it in a Ghostex chat with `claude attach {job}` and try again."
            )),
            DaemonResolution::Ambiguous { job, .. } => Some(format!(
                "This background Claude chat ({job}) is open in more than one terminal or Ghostex chat, so Ghostex can't tell which chat's connectors and approval cards to use. Detach it from the other terminal and try again."
            )),
        }
    }
}

/// Process-table queries needed for daemon detection and pane resolution; mocked in unit tests.
pub trait ProcessInspector {
    fn current_pid(&self) -> u32;
    fn parent(&self, pid: u32) -> Option<u32>;
    fn executable_stem(&self, pid: u32) -> Option<String>;
    fn executable_path(&self, pid: u32) -> Option<String>;
    fn arguments(&self, pid: u32) -> Option<Vec<String>>;
    fn environment(&self, pid: u32) -> Option<Vec<(String, String)>>;
    fn is_alive(&self, pid: u32, proc_start: Option<&str>) -> bool;
    fn process_started_at_ms(&self, _pid: u32) -> Option<i64> {
        None
    }
    fn claude_attach_candidates(&self) -> Vec<(u32, Vec<String>)>;
}

/// Returns `true` when this process's immediate parent is `ghostex-mcp tools mcp` or
/// `ghostex`/`gxserver tools mcp` (which already resolved the daemon chat and obtained approval
/// before spawning a `ghostex` CLI child).
pub fn parent_is_ghostex_tools_mcp() -> bool {
    let inspector = os::OsInspector::new();
    parent_is_ghostex_tools_mcp_in(&inspector)
}

pub(crate) fn parent_is_ghostex_tools_mcp_in(inspector: &dyn ProcessInspector) -> bool {
    let Some(ppid) = inspector.parent(inspector.current_pid()) else {
        return false;
    };
    let Some(stem) = inspector.executable_stem(ppid) else {
        return false;
    };
    let stem = stem.trim_start_matches('-').to_ascii_lowercase();
    let stem = stem.strip_suffix(".exe").unwrap_or(&stem);
    if !matches!(stem, "ghostex-mcp" | "ghostex" | "gxserver") {
        return false;
    }
    let Some(args) = inspector.arguments(ppid) else {
        return false;
    };
    args.get(1).map(String::as_str) == Some("tools")
        && args.get(2).map(String::as_str) == Some("mcp")
}

/// Reads the current process environment without panicking when any variable is not valid UTF-8.
fn own_environment() -> Vec<(String, String)> {
    env::vars_os()
        .map(|(key, value)| {
            (
                key.to_string_lossy().into_owned(),
                value.to_string_lossy().into_owned(),
            )
        })
        .collect()
}

/// Detects whether this process runs inside Claude Code's background daemon.
pub fn detect_hosted_context() -> HostedContext {
    let inspector = os::OsInspector::new();
    let own_env = own_environment();
    detect_hosted_context_in(&inspector, &own_env)
}

/// Resolves the current process's Claude daemon context and attached Ghostex chat.
pub fn resolve_current_daemon_session() -> DaemonResolution {
    let inspector = os::OsInspector::new();
    let own_env = own_environment();
    let context = detect_hosted_context_in(&inspector, &own_env);
    resolve_context_in(&inspector, &context)
}

/// Resolves the attached Ghostex chat for an already-detected [`HostedContext`].
pub fn resolve_context(context: &HostedContext) -> DaemonResolution {
    match context {
        HostedContext::NotDaemonHosted => DaemonResolution::NotDaemonHosted,
        HostedContext::DaemonUnknownJob => DaemonResolution::Unattached {
            job: None,
            watched_unknown_viewer: false,
        },
        HostedContext::DaemonJob { .. } => {
            let inspector = os::OsInspector::new();
            resolve_context_in(&inspector, context)
        }
    }
}

/// Resolves the attached Ghostex chat for a known `(config_dir, job)` pair (strict: refuses on
/// multiple viewers or simultaneous outside-Ghostex viewers).
pub fn resolve_job_session(config_dir: &Path, job: &str) -> DaemonResolution {
    let inspector = os::OsInspector::new();
    resolve_job_session_in(&inspector, config_dir, job)
}

/// Resolves the newest Ghostex chat attached to `(config_dir, job)` for status hooks.
/// Unlike [`resolve_job_session`], multiple Ghostex viewers during a hand-over or an extra viewer
/// outside Ghostex do not drop status events: the newest Ghostex pane wins.
pub fn resolve_job_session_for_hook(config_dir: &Path, job: &str) -> Option<AttachedSession> {
    let inspector = os::OsInspector::new();
    resolve_job_session_for_hook_in(&inspector, config_dir, job)
}

/// Lightweight metadata fingerprint of `<config_dir>/sessions` (directory mtime plus each `.json`
/// entry's name, byte length and mtime). Reads zero file contents and scans zero processes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionsDirStamp {
    dir_modified: Option<SystemTime>,
    entries: Vec<(String, u64, Option<SystemTime>)>,
}

/// Reads a lightweight metadata fingerprint of `<config_dir>/sessions` for cheap 1-second change
/// detection without scanning the process table.
pub fn sessions_dir_stamp(config_dir: &Path) -> Option<SessionsDirStamp> {
    let dir = config_dir.join("sessions");
    let dir_modified = fs::metadata(&dir)
        .ok()
        .and_then(|meta| meta.modified().ok());
    let read = fs::read_dir(&dir).ok()?;
    let mut entries = Vec::new();
    for entry in read.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.ends_with(".json") {
            continue;
        }
        let meta = entry.metadata().ok();
        let len = meta.as_ref().map(|m| m.len()).unwrap_or(0);
        let modified = meta.and_then(|m| m.modified().ok());
        entries.push((name, len, modified));
    }
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    Some(SessionsDirStamp {
        dir_modified,
        entries,
    })
}

/// Checks whether a single previously resolved viewer PID is still alive (and has the same start
/// time when known), without scanning the full process table.
pub fn viewer_still_alive(pid: u32, expected_start_ms: Option<i64>) -> bool {
    os::viewer_still_alive(pid, expected_start_ms)
}

/// Reads a single process's start time in milliseconds since the Unix epoch without scanning the
/// full process table.
pub fn process_started_at_ms(pid: u32) -> Option<i64> {
    os::process_started_at_ms(pid)
}

/// Reads the current `gxs_` session token for `(project_id, session_id)` from the `security.json`
/// sitting beside `auth_token_file`. Never reads `auth_token_file` itself (the owner token).
pub fn read_session_token_from_security_json(
    auth_token_file: &Path,
    project_id: &str,
    session_id: &str,
) -> Option<String> {
    let text = fs::read_to_string(auth_token_file.with_file_name("security.json")).ok()?;
    let saved: Value = serde_json::from_str(&text).ok()?;
    saved["sessionTokens"]
        .as_array()?
        .iter()
        .find(|entry| entry["projectId"] == project_id && entry["sessionId"] == session_id)
        .and_then(|entry| entry["token"].as_str())
        .map(str::trim)
        .filter(|token| token.starts_with("gxs_"))
        .map(str::to_string)
}

pub fn detect_hosted_context_in(
    inspector: &dyn ProcessInspector,
    own_env: &[(String, String)],
) -> HostedContext {
    match nearest_host_ancestor(inspector, inspector.current_pid()) {
        // A Ghostex pane (`zmx run` / `wmx serve-encoded`) nearer than any Claude daemon ancestor
        // (or with no daemon ancestor at all) proves this process belongs to that pane, even if
        // `CLAUDE_JOB_DIR` or `CLAUDE_CODE_SESSION_KIND` leaked in from a server started inside a
        // background Claude.
        Some(NearestHost::GhostexPane) => HostedContext::NotDaemonHosted,
        Some(NearestHost::ClaudeDaemon(ancestor_pid)) => {
            if let Some((config_dir, job)) = job_from_env(own_env) {
                return HostedContext::DaemonJob { config_dir, job };
            }
            if let Some(ancestor_env) = inspector.environment(ancestor_pid) {
                if let Some((config_dir, job)) = job_from_env(&ancestor_env) {
                    return HostedContext::DaemonJob { config_dir, job };
                }
            }
            HostedContext::DaemonUnknownJob
        }
        None => {
            if let Some((config_dir, job)) = job_from_env(own_env) {
                return HostedContext::DaemonJob { config_dir, job };
            }
            let kind_is_bg = env_value(own_env, "CLAUDE_CODE_SESSION_KIND")
                .is_some_and(|value| value.eq_ignore_ascii_case("bg"));
            if kind_is_bg {
                return HostedContext::DaemonUnknownJob;
            }
            HostedContext::NotDaemonHosted
        }
    }
}

pub fn resolve_context_in(
    inspector: &dyn ProcessInspector,
    context: &HostedContext,
) -> DaemonResolution {
    match context {
        HostedContext::NotDaemonHosted => DaemonResolution::NotDaemonHosted,
        HostedContext::DaemonUnknownJob => DaemonResolution::Unattached {
            job: None,
            watched_unknown_viewer: false,
        },
        HostedContext::DaemonJob { config_dir, job } => {
            resolve_job_session_in(inspector, config_dir, job)
        }
    }
}

struct JobViewer {
    pid: u32,
    recency_ms: i64,
}

struct CollectedViewers {
    has_live_bg: bool,
    is_spare: bool,
    is_unwatched: bool,
    viewers: Vec<JobViewer>,
}

fn collect_job_viewers(
    inspector: &dyn ProcessInspector,
    config_dir: &Path,
    job: &str,
) -> CollectedViewers {
    let mut has_live_bg = false;
    let mut is_spare = false;
    let mut is_unwatched = false;
    let mut live_bg_jobs = HashSet::new();
    let mut viewers: Vec<JobViewer> = Vec::new();
    let mut seen_viewers: HashSet<u32> = HashSet::new();

    if let Ok(entries) = fs::read_dir(config_dir.join("sessions")) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
                continue;
            }
            let Ok(text) = fs::read_to_string(&path) else {
                continue;
            };
            let Ok(record) = serde_json::from_str::<Value>(&text) else {
                continue;
            };
            let Some(pid) = record["pid"].as_u64().and_then(|p| u32::try_from(p).ok()) else {
                continue;
            };
            let proc_start = record["procStart"].as_str();
            let started_at_ms = record["startedAt"].as_i64();
            let proc_started_ms = inspector.process_started_at_ms(pid);
            if !inspector.is_alive(pid, proc_start)
                || !record_matches_process_start(proc_started_ms, started_at_ms, proc_start)
            {
                continue;
            }
            match record["kind"].as_str() {
                Some("bg") => {
                    if let Some(rec_job) = record["jobId"].as_str() {
                        if record["spare"].as_bool() != Some(true) {
                            live_bg_jobs.insert(rec_job.to_string());
                        }
                        if rec_job == job {
                            has_live_bg = true;
                            if record["spare"].as_bool() == Some(true) {
                                is_spare = true;
                            }
                            if record["unwatched"].as_bool() == Some(true) {
                                is_unwatched = true;
                            }
                        }
                    }
                }
                Some("interactive")
                    if record["parkedJobId"].as_str() == Some(job)
                        && is_claude_process(inspector, pid) =>
                {
                    if seen_viewers.insert(pid) {
                        let recency_ms = record["updatedAt"]
                            .as_i64()
                            .or(started_at_ms)
                            .or(proc_started_ms)
                            .unwrap_or(0);
                        viewers.push(JobViewer { pid, recency_ms });
                    }
                }
                _ => {}
            }
        }
    }

    if !is_spare && !is_unwatched {
        // Also include live `claude attach <target>` clients in the same CLAUDE_CONFIG_DIR: they
        // write no `<config>/sessions/<pid>.json` record of their own.
        for (pid, argv) in inspector.claude_attach_candidates() {
            let exe = inspector.executable_path(pid);
            let Some(target) = attach_target_with_exe(&argv, exe.as_deref()) else {
                continue;
            };
            if !viewer_matches_config_dir(inspector, pid, config_dir) {
                continue;
            }
            if !attach_target_matches_job(config_dir, &target, job, &live_bg_jobs) {
                continue;
            }
            if seen_viewers.insert(pid) {
                let recency_ms = inspector.process_started_at_ms(pid).unwrap_or(0);
                viewers.push(JobViewer { pid, recency_ms });
            }
        }
    }

    CollectedViewers {
        has_live_bg,
        is_spare,
        is_unwatched,
        viewers,
    }
}

pub fn resolve_job_session_in(
    inspector: &dyn ProcessInspector,
    config_dir: &Path,
    job: &str,
) -> DaemonResolution {
    let job = job.trim();
    if job.is_empty() || !is_safe_job_id(job) {
        return DaemonResolution::Unattached {
            job: None,
            watched_unknown_viewer: false,
        };
    }

    let collected = collect_job_viewers(inspector, config_dir, job);

    // A pre-warmed spare or unwatched background session has no active viewer, even if an
    // interactive Claude still keeps a stale `parkedJobId` while viewing another job in Agents View.
    if collected.is_spare || collected.is_unwatched {
        return DaemonResolution::Unattached {
            job: Some(job.to_string()),
            watched_unknown_viewer: false,
        };
    }

    if collected.viewers.is_empty() {
        return DaemonResolution::Unattached {
            job: Some(job.to_string()),
            watched_unknown_viewer: collected.has_live_bg,
        };
    }

    let mut sessions: BTreeMap<(String, String, String), u32> = BTreeMap::new();
    let mut outside_count = 0usize;

    for viewer in collected.viewers {
        match owning_ghostex_pane(inspector, viewer.pid)
            .as_deref()
            .and_then(parse_ghostex_session_name)
        {
            Some((server_id, project_id, session_id)) => {
                sessions
                    .entry((
                        server_id.to_string(),
                        project_id.to_string(),
                        session_id.to_string(),
                    ))
                    .or_insert(viewer.pid);
            }
            None => {
                outside_count += 1;
            }
        }
    }

    if sessions.is_empty() {
        return DaemonResolution::OutsideGhostex {
            job: job.to_string(),
        };
    }
    if sessions.len() > 1 || outside_count > 0 {
        return DaemonResolution::Ambiguous {
            job: job.to_string(),
            viewer_count: sessions.len() + outside_count,
        };
    }

    let ((server_id, project_id, session_id), viewer_pid) = sessions.into_iter().next().unwrap();
    let (base_url, auth_token_file, ghostex_home, dev_port, session_token) =
        read_viewer_session_env(inspector, viewer_pid, &server_id, &project_id, &session_id);

    DaemonResolution::Attached(AttachedSession {
        server_id,
        project_id,
        session_id,
        viewer_pid,
        base_url,
        auth_token_file,
        ghostex_home,
        dev_port,
        session_token,
    })
}

pub fn resolve_job_session_for_hook_in(
    inspector: &dyn ProcessInspector,
    config_dir: &Path,
    job: &str,
) -> Option<AttachedSession> {
    let job = job.trim();
    if job.is_empty() || !is_safe_job_id(job) {
        return None;
    }

    let collected = collect_job_viewers(inspector, config_dir, job);
    if collected.is_spare || collected.is_unwatched {
        return None;
    }

    let mut best: Option<(i64, u32, String, String, String)> = None;
    for viewer in collected.viewers {
        let Some((server_id, project_id, session_id)) = owning_ghostex_pane(inspector, viewer.pid)
            .as_deref()
            .and_then(parse_ghostex_session_name)
            .map(|(s, p, g)| (s.to_string(), p.to_string(), g.to_string()))
        else {
            continue;
        };
        let rank = (viewer.recency_ms, viewer.pid);
        if best
            .as_ref()
            .is_none_or(|(best_ms, best_pid, ..)| rank > (*best_ms, *best_pid))
        {
            best = Some((
                viewer.recency_ms,
                viewer.pid,
                server_id,
                project_id,
                session_id,
            ));
        }
    }

    let (_, viewer_pid, server_id, project_id, session_id) = best?;
    let (base_url, auth_token_file, ghostex_home, dev_port, session_token) =
        read_viewer_session_env(inspector, viewer_pid, &server_id, &project_id, &session_id);

    Some(AttachedSession {
        server_id,
        project_id,
        session_id,
        viewer_pid,
        base_url,
        auth_token_file,
        ghostex_home,
        dev_port,
        session_token,
    })
}

fn read_viewer_session_env(
    inspector: &dyn ProcessInspector,
    viewer_pid: u32,
    server_id: &str,
    project_id: &str,
    session_id: &str,
) -> (
    Option<String>,
    Option<PathBuf>,
    Option<PathBuf>,
    Option<String>,
    Option<String>,
) {
    let Some(env) = inspector.environment(viewer_pid) else {
        return (None, None, None, None, None);
    };
    let expected_ref = format!("{server_id}:{project_id}:{session_id}");
    let expected_zmx = format!("{server_id}-{project_id}-{session_id}");
    let expected_native = format!("{project_id}:{session_id}");

    // Every Ghostex session identifier present in the viewer's env must agree with the pane
    // proven by the process tree; if any disagrees, never trust that environment's token or URL.
    let env_agrees = env_value(&env, "GHOSTEX_GLOBAL_SESSION_REF")
        .is_none_or(|value| value == expected_ref)
        && env_value(&env, "GHOSTEX_SESSION_ID").is_none_or(|value| value == expected_zmx)
        && env_value(&env, "ZMX_SESSION").is_none_or(|value| value == expected_zmx)
        && env_value(&env, "GHOSTEX_NATIVE_SESSION_ID")
            .is_none_or(|value| value == expected_native);
    if !env_agrees {
        return (None, None, None, None, None);
    }

    let base_url = env_value(&env, "GHOSTEX_GXSERVER_BASE_URL");
    let auth_token_file = env_value(&env, "GHOSTEX_GXSERVER_AUTH_TOKEN_FILE").map(PathBuf::from);
    let ghostex_home = env_value(&env, "GHOSTEX_HOME").map(PathBuf::from);
    let dev_port = env_value(&env, "GHOSTEX_GXSERVER_DEV_PORT");
    let session_token =
        env_value(&env, "GHOSTEX_SESSION_TOKEN").filter(|token| token.starts_with("gxs_"));
    (
        base_url,
        auth_token_file,
        ghostex_home,
        dev_port,
        session_token,
    )
}

fn is_safe_job_id(job: &str) -> bool {
    !job.is_empty()
        && job != "."
        && job != ".."
        && !job.contains('/')
        && !job.contains('\\')
        && !job.contains('\0')
}

fn job_from_env(env: &[(String, String)]) -> Option<(PathBuf, String)> {
    let job_dir = env_value(env, "CLAUDE_JOB_DIR")?;
    let path = Path::new(&job_dir);
    let job = path.file_name()?.to_string_lossy().trim().to_string();
    if !is_safe_job_id(&job) {
        return None;
    }
    let config_dir = path
        .parent()
        .filter(|parent| parent.file_name().and_then(|n| n.to_str()) == Some("jobs"))
        .and_then(|jobs_dir| jobs_dir.parent())
        .map(Path::to_path_buf)
        .or_else(|| env_value(env, "CLAUDE_CONFIG_DIR").map(PathBuf::from))
        .unwrap_or_else(|| default_claude_config_dir(env));
    Some((config_dir, job))
}

fn default_claude_config_dir(env: &[(String, String)]) -> PathBuf {
    let home = if cfg!(windows) {
        env_value(env, "USERPROFILE").or_else(|| env_value(env, "HOME"))
    } else {
        env_value(env, "HOME").or_else(|| env_value(env, "USERPROFILE"))
    }
    .map(PathBuf::from)
    .unwrap_or_else(ghostex_paths::user_home_dir);
    ghostex_paths::agent_homes::claude_default_home(&home)
}

fn viewer_matches_config_dir(
    inspector: &dyn ProcessInspector,
    pid: u32,
    expected_config_dir: &Path,
) -> bool {
    let Some(env) = inspector.environment(pid) else {
        return false;
    };
    let viewer_dir = env_value(&env, "CLAUDE_CONFIG_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| default_claude_config_dir(&env));
    same_path(&viewer_dir, expected_config_dir)
}

fn same_path(a: &Path, b: &Path) -> bool {
    if let (Ok(ca), Ok(cb)) = (fs::canonicalize(a), fs::canonicalize(b)) {
        return ca == cb;
    }
    let norm = |p: &Path| {
        let s = p.to_string_lossy();
        let trimmed = s.trim_end_matches(['/', '\\']);
        if cfg!(windows) {
            trimmed.to_ascii_lowercase()
        } else {
            trimmed.to_string()
        }
    };
    norm(a) == norm(b)
}

fn env_value(env: &[(String, String)], key: &str) -> Option<String> {
    env.iter()
        .find(|(name, _)| {
            if cfg!(windows) {
                name.eq_ignore_ascii_case(key)
            } else {
                name == key
            }
        })
        .map(|(_, value)| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

enum NearestHost {
    ClaudeDaemon(u32),
    GhostexPane,
}

fn nearest_host_ancestor(inspector: &dyn ProcessInspector, start_pid: u32) -> Option<NearestHost> {
    let mut current = start_pid;
    for _ in 0..64 {
        let parent = inspector.parent(current)?;
        if is_claude_daemon_process(inspector, parent) {
            return Some(NearestHost::ClaudeDaemon(parent));
        }
        if is_ghostex_pane_host(inspector, parent) {
            return Some(NearestHost::GhostexPane);
        }
        current = parent;
    }
    None
}

fn is_ghostex_pane_host(inspector: &dyn ProcessInspector, pid: u32) -> bool {
    let Some(stem) = inspector.executable_stem(pid) else {
        return false;
    };
    let stem = stem.trim_start_matches('-').to_ascii_lowercase();
    let stem = stem.strip_suffix(".exe").unwrap_or(&stem);
    if stem == "zmx" {
        return inspector
            .arguments(pid)
            .and_then(|args| {
                (args.get(1).map(String::as_str) == Some("run"))
                    .then(|| args.get(2).cloned())
                    .flatten()
            })
            .is_some_and(|name| parse_ghostex_session_name(&name).is_some());
    }
    if stem == "wmx" {
        return inspector
            .arguments(pid)
            .and_then(|args| wmx_host_session_name_from_args(&args))
            .is_some_and(|name| parse_ghostex_session_name(&name).is_some());
    }
    false
}

fn is_claude_daemon_process(inspector: &dyn ProcessInspector, pid: u32) -> bool {
    let Some(argv) = inspector.arguments(pid) else {
        return false;
    };
    let Some(subcommand_args) = claude_argv_tail(&argv, inspector.executable_path(pid).as_deref())
    else {
        return false;
    };
    subcommand_args.first().map(String::as_str) == Some("daemon")
        || subcommand_args.iter().any(|token| {
            matches!(
                token.as_str(),
                "--bg-pty-host" | "bg-pty-host" | "--bg-spare" | "bg-spare"
            )
        })
}

fn is_claude_process(inspector: &dyn ProcessInspector, pid: u32) -> bool {
    if let Some(stem) = inspector.executable_stem(pid) {
        let lower = stem.trim_start_matches('-').to_ascii_lowercase();
        let lower = lower.strip_suffix(".exe").unwrap_or(&lower);
        if matches!(lower, "claude" | "openclaude") {
            return true;
        }
    }
    if let Some(path) = inspector.executable_path(pid) {
        if is_claude_version_path(&path) {
            return true;
        }
    }
    inspector
        .arguments(pid)
        .is_some_and(|argv| claude_argv_tail(&argv, None).is_some())
}

pub(super) fn is_claude_version_path(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    lower.contains("/claude/versions/") || lower.contains("\\claude\\versions\\")
}

fn is_claude_code_package_script(script: &str) -> bool {
    let lower = script.to_ascii_lowercase();
    lower.contains("/@anthropic-ai/claude-code/")
        || lower.contains("\\@anthropic-ai\\claude-code\\")
}

/// How much later than the record's `startedAt` a Unix process may have started and still be the
/// process that wrote the record (matches `server/src/agent_hooks/claude_session_record.rs`).
const RECORD_START_SLACK_MS: i64 = 2_000;

/// Checks whether a live process started at `process_start_ms` (whole-second ms since Unix epoch)
/// can be the process described by a `<config>/sessions/<pid>.json` record.
pub(crate) fn record_matches_process_start(
    process_start_ms: Option<i64>,
    started_at_ms: Option<i64>,
    proc_start: Option<&str>,
) -> bool {
    let Some(process_start_ms) = process_start_ms else {
        return true;
    };
    if let Some(started_at_ms) = started_at_ms.filter(|value| *value > 0) {
        return process_start_ms <= started_at_ms + RECORD_START_SLACK_MS;
    }
    match proc_start.and_then(parse_utc_lstart) {
        Some(record_start_ms) => (record_start_ms - process_start_ms).abs() <= 1_000,
        None => true,
    }
}

/// Parses UTC `ps -o lstart=` output (`"Thu Nov  5 14:27:39 2026"`) into ms since Unix epoch
/// without adding a date-parsing crate to `ghostex-mcp`.
fn parse_utc_lstart(text: &str) -> Option<i64> {
    let parts: Vec<&str> = text.split_whitespace().collect();
    if parts.len() != 5 {
        return None;
    }
    let month: u32 = match parts[1] {
        "Jan" => 1,
        "Feb" => 2,
        "Mar" => 3,
        "Apr" => 4,
        "May" => 5,
        "Jun" => 6,
        "Jul" => 7,
        "Aug" => 8,
        "Sep" => 9,
        "Oct" => 10,
        "Nov" => 11,
        "Dec" => 12,
        _ => return None,
    };
    let day: u32 = parts[2].parse().ok()?;
    let year: i64 = parts[4].parse().ok()?;
    if !(1..=31).contains(&day) || !(1970..=9999).contains(&year) {
        return None;
    }
    let mut hms = parts[3].split(':');
    let hour: u32 = hms.next()?.parse().ok()?;
    let minute: u32 = hms.next()?.parse().ok()?;
    let second: u32 = hms.next()?.parse().ok()?;
    if hms.next().is_some() || hour >= 24 || minute >= 60 || second > 60 {
        return None;
    }
    let y = year - i64::from(month <= 2);
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let m = i64::from(month);
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + i64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    let secs = days
        .checked_mul(86_400)?
        .checked_add(i64::from(hour) * 3_600 + i64::from(minute) * 60 + i64::from(second))?;
    secs.checked_mul(1_000)
}

fn basename_lower(program: &str) -> String {
    let base = program
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(program)
        .trim_matches('"')
        .to_ascii_lowercase();
    base.strip_suffix(".exe").unwrap_or(&base).to_string()
}

/// If `argv` launches `claude` or `openclaude` (directly, via a version binary path, or through
/// `node`/`bun`), returns the slice of arguments after the Claude program token.
pub(super) fn claude_argv_tail<'a>(
    argv: &'a [String],
    exe_path: Option<&str>,
) -> Option<&'a [String]> {
    let first = argv.first()?;
    let base = basename_lower(first);
    if matches!(base.as_str(), "claude" | "openclaude")
        || is_claude_version_path(first)
        || exe_path.is_some_and(is_claude_version_path)
    {
        return Some(&argv[1..]);
    }
    if matches!(base.as_str(), "node" | "bun") {
        let script = argv.get(1)?;
        let script_base = basename_lower(script);
        if script_base == "claude"
            || script_base == "openclaude"
            || script_base.starts_with("claude.")
            || script_base.starts_with("openclaude.")
            || (matches!(script_base.as_str(), "cli.js" | "cli.mjs")
                && is_claude_code_package_script(script))
        {
            return Some(&argv[2..]);
        }
    }
    None
}

/// Flags that consume the following argument before a Claude subcommand.
const CLAUDE_VALUE_FLAGS: &[&str] = &[
    "-r",
    "--resume",
    "--model",
    "--fallback-model",
    "--permission-mode",
    "--effort",
    "--mcp-config",
    "--settings",
    "--setting-sources",
    "--add-dir",
    "--allowedTools",
    "--allowed-tools",
    "--disallowedTools",
    "--disallowed-tools",
    "--system-prompt",
    "--append-system-prompt",
    "--session-id",
    "--agent",
    "--output-format",
    "--input-format",
    "--max-turns",
    "--max-budget-usd",
];

/// Parses the `<id|name>` target from a `claude [flags...] attach <id|name>` command line.
pub fn attach_target(argv: &[String]) -> Option<String> {
    attach_target_with_exe(argv, None)
}

fn attach_target_with_exe(argv: &[String], exe_path: Option<&str>) -> Option<String> {
    let tail = claude_argv_tail(argv, exe_path)?;
    attach_target_from_args(tail)
}

pub(super) fn attach_target_from_args(args: &[String]) -> Option<String> {
    let mut index = 0;
    while index < args.len() {
        let word = args[index].as_str();
        if matches!(word, "-p" | "--print") || word.starts_with("--print=") {
            return None;
        }
        if word.starts_with('-') {
            if !word.contains('=') && CLAUDE_VALUE_FLAGS.contains(&word) {
                index += 2;
            } else {
                index += 1;
            }
            continue;
        }
        if word != "attach" {
            return None;
        }
        let target = args[index + 1..]
            .iter()
            .map(|token| token.trim_matches('"'))
            .filter(|token| !token.is_empty() && !token.starts_with('-'))
            .collect::<Vec<_>>()
            .join(" ");
        return (!target.is_empty()).then_some(target);
    }
    None
}

fn attach_target_matches_job(
    config_dir: &Path,
    target: &str,
    job: &str,
    live_bg_jobs: &HashSet<String>,
) -> bool {
    if target == job {
        return true;
    }
    find_job_in_config_dir(config_dir, target, live_bg_jobs).as_deref() == Some(job)
}

/// Resolves a `claude attach <target>` argument within one `CLAUDE_CONFIG_DIR` (`jobs/<id>/state.json`).
/// Returns `None` when no job matches or when a prefix/name matches more than one best candidate.
fn find_job_in_config_dir(
    config_dir: &Path,
    target: &str,
    live_bg_jobs: &HashSet<String>,
) -> Option<String> {
    let entries = fs::read_dir(config_dir.join("jobs")).ok()?;
    let mut exact_job = None;
    let mut session_matches: Vec<String> = Vec::new();
    let mut named: Vec<(bool, bool, String)> = Vec::new();
    let wanted_lower = target.to_lowercase();

    for entry in entries.flatten() {
        let job_id = entry.file_name().to_string_lossy().into_owned();
        if job_id == target {
            exact_job = Some(job_id);
            break;
        }
        let Some(state) = fs::read_to_string(entry.path().join("state.json"))
            .ok()
            .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
        else {
            continue;
        };
        let session_id = state["sessionId"]
            .as_str()
            .map(str::trim)
            .unwrap_or_default();
        if !session_id.is_empty() && session_id.starts_with(target) {
            session_matches.push(job_id.clone());
            continue;
        }
        let name = state["name"]
            .as_str()
            .map(str::trim)
            .unwrap_or_default()
            .to_lowercase();
        if !wanted_lower.is_empty() && name.contains(&wanted_lower) {
            named.push((name == wanted_lower, live_bg_jobs.contains(&job_id), job_id));
        }
    }

    if exact_job.is_some() {
        return exact_job;
    }
    if session_matches.len() == 1 {
        return session_matches.into_iter().next();
    }
    if session_matches.len() > 1 {
        return None;
    }
    if named.is_empty() {
        return None;
    }
    named.sort_by_key(|(exact, live, _)| (!*exact, !*live));
    let best_rank = (named[0].0, named[0].1);
    let tied = named
        .iter()
        .filter(|(exact, live, _)| (*exact, *live) == best_rank)
        .count();
    (tied == 1).then(|| named.into_iter().next().unwrap().2)
}

/// Parses a Ghostex zmx/wmx session name (`S<id>-P<id>-G<id>`).
pub fn parse_ghostex_session_name(name: &str) -> Option<(&str, &str, &str)> {
    let mut parts = name.trim().split('-');
    let (Some(server), Some(project), Some(session), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return None;
    };
    let ok = server.starts_with('S')
        && server.len() > 1
        && project.starts_with('P')
        && project.len() > 1
        && session.starts_with('G')
        && session.len() > 1;
    ok.then_some((server, project, session))
}

const UNIX_SHELLS: &[&str] = &[
    "sh", "bash", "zsh", "fish", "dash", "ksh", "tcsh", "csh", "nu", "env", "login",
];

const WINDOWS_LAUNCHERS: &[&str] = &[
    "pwsh",
    "powershell",
    "cmd",
    "bash",
    "sh",
    "zsh",
    "fish",
    "dash",
    "nu",
    "env",
    "login",
    "cswap",
    "python",
    "pythonw",
];

fn is_windows_launcher(stem: &str) -> bool {
    WINDOWS_LAUNCHERS.contains(&stem) || stem.starts_with("python3")
}

/// Walks up from `viewer_pid` through allowed shells/launchers only, returning the owning
/// `zmx run <name>` or `wmx serve-encoded <base64>` session name.
pub fn owning_ghostex_pane(inspector: &dyn ProcessInspector, viewer_pid: u32) -> Option<String> {
    let mut current = viewer_pid;
    for _ in 0..64 {
        let parent = inspector.parent(current)?;
        let stem = inspector
            .executable_stem(parent)?
            .trim_start_matches('-')
            .to_ascii_lowercase();
        let stem = stem.strip_suffix(".exe").unwrap_or(&stem);
        if stem == "zmx" {
            let args = inspector.arguments(parent)?;
            return (args.get(1).map(String::as_str) == Some("run"))
                .then(|| args.get(2).cloned())
                .flatten();
        }
        if stem == "wmx" {
            let args = inspector.arguments(parent)?;
            return wmx_host_session_name_from_args(&args);
        }
        let allowed = if cfg!(windows) {
            is_windows_launcher(stem)
        } else {
            UNIX_SHELLS.contains(&stem)
        };
        if !allowed {
            return None;
        }
        current = parent;
    }
    None
}

fn wmx_host_session_name_from_args(args: &[String]) -> Option<String> {
    if args.get(1).map(String::as_str) != Some("serve-encoded") {
        return None;
    }
    let encoded = args.get(2)?;
    let decoded = decode_base64_standard(encoded)?;
    let launch: Value = serde_json::from_slice(&decoded).ok()?;
    launch["name"]
        .as_str()
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_string)
}

/// Small RFC 4648 standard base64 decoder (avoids adding the `base64` crate to `ghostex-mcp`).
fn decode_base64_standard(input: &str) -> Option<Vec<u8>> {
    let clean: Vec<u8> = input.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    if clean.is_empty() || clean.len() % 4 != 0 {
        return None;
    }
    let val = |b: u8| -> Option<u8> {
        match b {
            b'A'..=b'Z' => Some(b - b'A'),
            b'a'..=b'z' => Some(b - b'a' + 26),
            b'0'..=b'9' => Some(b - b'0' + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    };
    let mut out = Vec::with_capacity((clean.len() / 4) * 3);
    for (idx, chunk) in clean.chunks_exact(4).enumerate() {
        let last = idx + 1 == clean.len() / 4;
        let a = val(chunk[0])?;
        let b = val(chunk[1])?;
        out.push((a << 2) | (b >> 4));
        if chunk[2] == b'=' {
            if !last || chunk[3] != b'=' {
                return None;
            }
            break;
        }
        let c = val(chunk[2])?;
        out.push((b << 4) | (c >> 2));
        if chunk[3] == b'=' {
            if !last {
                return None;
            }
            break;
        }
        let d = val(chunk[3])?;
        out.push((c << 6) | d);
    }
    Some(out)
}

#[cfg_attr(not(any(windows, test)), allow(dead_code))]
pub(super) fn split_windows_command_line(line: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    let mut token_started = false;
    for ch in line.chars() {
        match ch {
            '"' => {
                in_quotes = !in_quotes;
                token_started = true;
            }
            c if c.is_whitespace() && !in_quotes => {
                if token_started {
                    args.push(std::mem::take(&mut current));
                    token_started = false;
                }
            }
            other => {
                current.push(other);
                token_started = true;
            }
        }
    }
    if token_started {
        args.push(current);
    }
    args
}
