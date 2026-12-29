//! Whether Ghostex uses its hooks for Claude, Codex and OpenCode, or follows them from what each
//! agent writes itself (server/src/hookless_activity/), and the agents a fallback put a hook back for.
//!
//! CDXC:AgentHooks 2026-11-12 DECISION:
//! Asked how Ghostex should stop relying on its agent hooks, the user picked "A. Go, with a safety net": "Stop installing the hooks and remove Ghostex's own. Keep the hook code with a 'Use agent hooks' setting. Ghostex switches back to a hook automatically when its watcher can't see a running agent (for example after an agent update changes its files), and says so in the chat." So while Use agent hooks (`useAgentHooks`, off by default) is off, Ghostex installs and repairs no hook for these three agents, removes the ones it wrote (hook_free_cleanup.rs), reports their hook as `notRequired`, and their watchers drive every session; every other agent keeps its hooks. Claude before 2.1.172 writes no session record, so it always keeps its hook. On Codex the user answered earlier (Q935) "Ask to update": Codex 0.162 and older gets no hook either, and its chat asks to update it (hook_free_fallback.rs). Use agent hooks on brings back the hooks for all three, as before.
//! CDXC:AgentHooks 2026-11-12 WHY:
//! It replaces the Debugging switch "Track Claude without its hooks" (`claudeHookFreeActivity`). A saved `true` there asked for what is now the default, so nothing has to move; a saved `false` was that switch's default, which the desktop writes into the settings file for everyone, so it records no wish for hooks and is not carried over.
//! SEE-ALSO: server/src/agent_hooks/api.rs (status and install), server/src/hookless_activity/drive.rs and agent_drive.rs (who drives), server/src/hookless_activity/hook_free_fallback.rs (the safety net), packages/settings-catalog/src/pages/agents.rs (the setting).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::managed_tools::probe_cache::{ProbeOutcome, ProgramProbeCache};
use crate::paths::GxserverPaths;

/// The setting: on, Ghostex installs and uses the hooks of the three agents below.
pub(crate) const USE_AGENT_HOOKS: &str = "useAgentHooks";
/// The agents Ghostex follows without hooks while Use agent hooks is off.
pub(crate) const HOOK_FREE_AGENTS: &[&str] = &["claude", "codex", "opencode"];
/// The first Claude Code that writes `<config>/sessions/<pid>.json`.
pub(crate) const CLAUDE_SESSION_RECORDS_SINCE: &str = "2.1.172";
/// The first Codex that reports its state as OSC 7501 (approvals and questions included).
pub(crate) const CODEX_PROGRAM_STATUS_SINCE: &str = "0.163.0";

/// How long one read of the setting is trusted: the hook gate reads it for every hook event.
const SETTING_TTL: Duration = Duration::from_secs(2);
/// How long a CLI version read is trusted before it is read again (agents update themselves).
const VERSION_TTL: Duration = Duration::from_secs(30 * 60);

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|error| error.into_inner())
}

static SETTING: LazyLock<Mutex<HashMap<PathBuf, (Instant, bool)>>> =
    LazyLock::new(Default::default);
/// The installed CLI's version by agent: good reads stand for `VERSION_TTL`; failed or timed-out
/// reads back off briefly and try again.
static VERSIONS: LazyLock<ProgramProbeCache<&'static str, String>> =
    LazyLock::new(|| ProgramProbeCache::with_good_ttl(VERSION_TTL));

/// Whether Use agent hooks is on. A missing key is the shipped default (off); tests that do not
/// write the key keep the hooks, so the hook tests run as before.
pub(crate) fn use_agent_hooks(paths: &GxserverPaths) -> bool {
    let key = crate::shared_settings_file::shared_settings_path(paths);
    if let Some((at, on)) = lock(&SETTING).get(&key) {
        if at.elapsed() < SETTING_TTL {
            return *on;
        }
    }
    let on = crate::shared_settings_file::read_shared_settings(paths)
        .and_then(|settings| settings.get(USE_AGENT_HOOKS).and_then(Value::as_bool))
        .unwrap_or(cfg!(test));
    lock(&SETTING).insert(key, (Instant::now(), on));
    on
}

/// Forgets the cached setting, so a change made a moment ago is read at once.
pub(crate) fn forget_cached_setting() {
    lock(&SETTING).clear();
}

pub(crate) fn is_hook_free_agent(agent_id: &str) -> bool {
    HOOK_FREE_AGENTS.contains(&agent_id)
}

/// Whether `version` is a release before `since` (an unreadable version is not).
pub(crate) fn version_before(version: &str, since: &str) -> bool {
    crate::agent_cli::latest::version_in(version)
        .is_some_and(|version| crate::agent_cli::latest::is_newer(since, &version))
}

/// The rule on its own: the agent is one of the three, Use agent hooks is off, and it is not a
/// Claude too old to write session records.
pub(crate) fn hook_free_with(
    use_hooks: bool,
    agent_id: &str,
    claude_version: Option<&str>,
) -> bool {
    is_hook_free_agent(agent_id)
        && !use_hooks
        && !(agent_id == "claude"
            && claude_version
                .is_some_and(|version| version_before(version, CLAUDE_SESSION_RECORDS_SINCE)))
}

/// Whether Ghostex follows `agent_id` without its hook on this computer.
pub(crate) fn hook_free(paths: &GxserverPaths, agent_id: &str) -> bool {
    if !is_hook_free_agent(agent_id) {
        return false;
    }
    let claude_version = (agent_id == "claude")
        .then(|| known_cli_version("claude"))
        .flatten();
    hook_free_with(use_agent_hooks(paths), agent_id, claude_version.as_deref())
}

/// The installed CLI's version as last read, without reading it.
pub(crate) fn known_cli_version(agent_id: &str) -> Option<String> {
    VERSIONS.peek_good(agent_id)
}

/// Reads the installed CLI's version again when the last good read is older than `VERSION_TTL`,
/// or after a failed/timed-out read's retry pause (blocking: it runs `<cli> --version`). Returns
/// the version.
pub(crate) fn refresh_cli_version(agent_id: &'static str, home: &Path) -> Option<String> {
    VERSIONS
        .get_or_probe_key(agent_id, || match read_cli_version(agent_id, home) {
            Some(version) => ProbeOutcome::Good(version),
            None => ProbeOutcome::Failed(None),
        })
        .value
}

fn read_cli_version(binary: &str, home: &Path) -> Option<String> {
    let executable = crate::agent_cli::process::resolve(binary, home)?;
    let mut command = crate::platform::process::background_command(&executable);
    command.arg("--version").current_dir(home);
    #[cfg(not(windows))]
    command.env(
        "PATH",
        super::probing::normalize_gxserver_process_path(
            std::env::var("PATH").ok().as_deref(),
            home,
        ),
    );
    let output = super::probing::run_command_stdout_with_timeout(command, Duration::from_secs(10))?;
    crate::agent_cli::latest::version_in(&output)
}

#[cfg(test)]
pub(crate) fn set_cli_version_for_test(agent_id: &'static str, version: Option<&str>) {
    match version {
        Some(version) => VERSIONS.seed_good(agent_id, version.to_string()),
        None => VERSIONS.forget(agent_id),
    }
}

/// What the safety net decided, kept across restarts in `<state>/agent-hooks/hook-fallbacks.json`.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Fallbacks {
    /// The agents whose hook a fallback installed, which the start cleanup keeps.
    #[serde(default)]
    pub agents: BTreeMap<String, FallbackRecord>,
    /// The sessions their hook drives (`<projectId>:<sessionId>`), each told so once.
    #[serde(default)]
    pub sessions: BTreeMap<String, FallbackRecord>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct FallbackRecord {
    pub agent_id: String,
    pub reason: String,
    pub at: String,
    /// Set on an `agents` entry once `SESSION_LIMIT` evicted one of its sessions from `sessions`,
    /// so startup pruning does not treat that agent as unused while an evicted session may still be
    /// open.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub sessions_capped: bool,
}

/// Sessions kept in the file: older ones are long gone or long settled.
const SESSION_LIMIT: usize = 500;

static FALLBACKS: LazyLock<Mutex<Option<(PathBuf, Fallbacks)>>> = LazyLock::new(Default::default);

fn fallbacks_path(paths: &GxserverPaths) -> PathBuf {
    paths
        .app_state_dir
        .join("agent-hooks")
        .join("hook-fallbacks.json")
}

fn write_fallbacks(paths: &GxserverPaths, snapshot: &Fallbacks) {
    let path = fallbacks_path(paths);
    if snapshot.agents.is_empty() && snapshot.sessions.is_empty() {
        let _ = std::fs::remove_file(&path);
        return;
    }
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(text) = serde_json::to_string_pretty(snapshot) {
        let temp = super::probing::temp_path_for(&path);
        if std::fs::write(&temp, text).is_ok() {
            let _ = std::fs::rename(&temp, &path);
        }
    }
}

fn with_fallbacks<T>(paths: &GxserverPaths, read: impl FnOnce(&mut Fallbacks) -> T) -> T {
    let path = fallbacks_path(paths);
    let mut cached = lock(&FALLBACKS);
    if cached.as_ref().is_none_or(|(known, _)| *known != path) {
        let loaded = std::fs::read_to_string(&path)
            .ok()
            .and_then(|text| serde_json::from_str::<Fallbacks>(&text).ok())
            .unwrap_or_default();
        *cached = Some((path, loaded));
    }
    let (_, fallbacks) = cached.as_mut().expect("loaded");
    read(fallbacks)
}

pub(crate) fn session_key(project_id: &str, session_id: &str) -> String {
    format!("{project_id}:{session_id}")
}

/// The agents whose hook a fallback installed.
pub(crate) fn fallback_agents(paths: &GxserverPaths) -> HashSet<String> {
    with_fallbacks(paths, |fallbacks| {
        fallbacks.agents.keys().cloned().collect()
    })
}

/// Whether any session is currently recorded in the fallback file.
pub(crate) fn has_fallback_sessions(paths: &GxserverPaths) -> bool {
    with_fallbacks(paths, |fallbacks| !fallbacks.sessions.is_empty())
}

/// Whether the session fell back to its agent's hook: its hook drives it, its watcher does not.
pub(crate) fn session_fell_back(paths: &GxserverPaths, project_id: &str, session_id: &str) -> bool {
    with_fallbacks(paths, |fallbacks| {
        fallbacks
            .sessions
            .contains_key(&session_key(project_id, session_id))
    })
}

/// Records a session's fallback (and its agent's). Returns `false` when the session already had one.
pub(crate) fn record_fallback(
    paths: &GxserverPaths,
    agent_id: &str,
    project_id: &str,
    session_id: &str,
    reason: &str,
) -> bool {
    record_fallback_with_limit(
        paths,
        agent_id,
        project_id,
        session_id,
        reason,
        SESSION_LIMIT,
    )
}

fn record_fallback_with_limit(
    paths: &GxserverPaths,
    agent_id: &str,
    project_id: &str,
    session_id: &str,
    reason: &str,
    limit: usize,
) -> bool {
    let record = FallbackRecord {
        agent_id: agent_id.to_string(),
        reason: reason.to_string(),
        at: super::probing::now_iso(),
        sessions_capped: false,
    };
    let snapshot = with_fallbacks(paths, |fallbacks| {
        let key = session_key(project_id, session_id);
        if fallbacks.sessions.contains_key(&key) {
            return None;
        }
        fallbacks.sessions.insert(key, record.clone());
        fallbacks
            .agents
            .entry(agent_id.to_string())
            .or_insert(record);
        while fallbacks.sessions.len() > limit {
            let oldest = fallbacks
                .sessions
                .iter()
                .min_by(|a, b| a.1.at.cmp(&b.1.at))
                .map(|(key, _)| key.clone());
            match oldest {
                Some(key) => {
                    if let Some(evicted) = fallbacks.sessions.remove(&key) {
                        if let Some(agent_record) = fallbacks.agents.get_mut(&evicted.agent_id) {
                            agent_record.sessions_capped = true;
                        }
                    }
                }
                None => break,
            }
        }
        Some(fallbacks.clone())
    });
    let Some(snapshot) = snapshot else {
        return false;
    };
    write_fallbacks(paths, &snapshot);
    true
}

/// Drops closed or deleted sessions from the fallback record, then drops any agent whose tracked
/// sessions are all gone so startup cleanup removes its Ghostex hooks.
///
/// CDXC:AgentHooks 2026-12-29 DECISION:
/// Issue #3202 (Q3562, "Until no chat needs them"): hooks a chat asked for stay across restarts
/// while at least one chat that asked is still open (sleeping chats count as open), and are
/// removed at the next start of Ghostex once every chat that asked is closed or deleted. This
/// refines the 2026-11-12 safety-net decision (hook_free_cleanup.rs), which kept fallback hooks
/// indefinitely. An agent whose entries were evicted by `SESSION_LIMIT` (or that had no tracked
/// session entries before pruning) is not treated as unused here.
pub(crate) fn prune_closed_fallbacks(
    paths: &GxserverPaths,
    open_sessions: &HashSet<String>,
) -> Vec<String> {
    let (dropped_agents, snapshot) = with_fallbacks(paths, |fallbacks| {
        if fallbacks.sessions.is_empty() {
            return (Vec::new(), None);
        }
        let agents_with_sessions_before: HashSet<String> = fallbacks
            .sessions
            .values()
            .map(|record| record.agent_id.clone())
            .collect();
        let before_sessions = fallbacks.sessions.len();
        let mut moved_updates = Vec::new();
        let mut rekeyed = false;
        fallbacks.sessions.retain(|key, record| {
            if open_sessions.contains(key) {
                return true;
            }
            if let Some((project_id, session_id)) = key.split_once(':') {
                let (moved_project, moved_session) =
                    crate::no_project::moved_refs::followed_pair(project_id, session_id);
                if moved_project != project_id || moved_session != session_id {
                    let moved_key = session_key(&moved_project, &moved_session);
                    if open_sessions.contains(&moved_key) {
                        moved_updates.push((moved_key, record.clone()));
                        rekeyed = true;
                        return false;
                    }
                }
            }
            false
        });
        for (moved_key, record) in moved_updates {
            fallbacks.sessions.entry(moved_key).or_insert(record);
        }
        let agents_with_sessions_after: HashSet<String> = fallbacks
            .sessions
            .values()
            .map(|record| record.agent_id.clone())
            .collect();
        let mut dropped = Vec::new();
        fallbacks.agents.retain(|agent_id, record| {
            let keep = record.sessions_capped
                || !agents_with_sessions_before.contains(agent_id)
                || agents_with_sessions_after.contains(agent_id);
            if !keep {
                dropped.push(agent_id.clone());
            }
            keep
        });
        let changed = rekeyed || fallbacks.sessions.len() != before_sessions || !dropped.is_empty();
        (dropped, changed.then(|| fallbacks.clone()))
    });
    if let Some(snapshot) = snapshot {
        write_fallbacks(paths, &snapshot);
    }
    dropped_agents
}

/// Forgets one agent and every session that fell back for it (called after Uninstall removes its
/// hooks). Returns the forgotten `(project_id, session_id)` pairs so their hook-free watcher and
/// chat cards can resume cleanly.
pub(crate) fn forget_agent(paths: &GxserverPaths, agent_id: &str) -> Vec<(String, String)> {
    let (forgotten, snapshot) = with_fallbacks(paths, |fallbacks| {
        let removed_agent = fallbacks.agents.remove(agent_id).is_some();
        let mut forgotten = Vec::new();
        fallbacks.sessions.retain(|key, record| {
            if record.agent_id == agent_id {
                if let Some((project_id, session_id)) = key.split_once(':') {
                    forgotten.push((project_id.to_string(), session_id.to_string()));
                }
                false
            } else {
                true
            }
        });
        let changed = removed_agent || !forgotten.is_empty();
        (forgotten, changed.then(|| fallbacks.clone()))
    });
    if let Some(snapshot) = snapshot {
        write_fallbacks(paths, &snapshot);
    }
    forgotten
}

/// Forgets every fallback (Use agent hooks turned on: the hooks drive everything again).
pub(crate) fn clear_fallbacks(paths: &GxserverPaths) {
    with_fallbacks(paths, |fallbacks| *fallbacks = Fallbacks::default());
    let _ = std::fs::remove_file(fallbacks_path(paths));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_claude_codex_and_opencode_go_without_hooks_and_only_while_the_setting_is_off() {
        for agent in ["claude", "codex", "opencode"] {
            assert!(hook_free_with(false, agent, None), "{agent}");
            assert!(!hook_free_with(true, agent, None), "{agent}");
        }
        for agent in ["pi", "cursor", "omp"] {
            assert!(!hook_free_with(false, agent, None), "{agent}");
        }
    }

    #[test]
    fn a_claude_without_session_records_keeps_its_hook() {
        assert!(!hook_free_with(
            false,
            "claude",
            Some("2.1.171 (Claude Code)")
        ));
        assert!(hook_free_with(
            false,
            "claude",
            Some("2.1.172 (Claude Code)")
        ));
        assert!(hook_free_with(
            false,
            "claude",
            Some("2.1.296 (Claude Code)")
        ));
        // An unreadable version is not an old one.
        assert!(hook_free_with(false, "claude", Some("unknown")));
        assert!(version_before(
            "codex-cli 0.162.1",
            CODEX_PROGRAM_STATUS_SINCE
        ));
        assert!(!version_before(
            "codex-cli 0.163.0",
            CODEX_PROGRAM_STATUS_SINCE
        ));
    }

    #[test]
    fn the_setting_is_read_from_the_settings_file() {
        let temp = tempfile::tempdir().expect("tempdir");
        let paths = crate::paths::get_gxserver_paths(Some(temp.path().to_path_buf()));
        // No key in a test keeps the hooks (the shipped default is off, see `use_agent_hooks`).
        assert!(use_agent_hooks(&paths));
        std::fs::create_dir_all(&paths.app_config_dir).expect("dir");
        std::fs::write(
            crate::shared_settings_file::shared_settings_path(&paths),
            r#"{"useAgentHooks": false}"#,
        )
        .expect("settings");
        forget_cached_setting();
        assert!(!use_agent_hooks(&paths));
        assert!(hook_free(&paths, "codex"));
        assert!(!hook_free(&paths, "pi"));
    }

    #[test]
    fn a_session_falls_back_once_and_its_agent_is_remembered() {
        let temp = tempfile::tempdir().expect("tempdir");
        let paths = crate::paths::get_gxserver_paths(Some(temp.path().to_path_buf()));
        assert!(!session_fell_back(&paths, "P1", "G1"));
        assert!(record_fallback(&paths, "claude", "P1", "G1", "no record"));
        assert!(!record_fallback(&paths, "claude", "P1", "G1", "no record"));
        assert!(session_fell_back(&paths, "P1", "G1"));
        assert!(!session_fell_back(&paths, "P1", "G2"));
        assert_eq!(
            fallback_agents(&paths),
            HashSet::from(["claude".to_string()])
        );
        let saved: Fallbacks =
            serde_json::from_str(&std::fs::read_to_string(fallbacks_path(&paths)).expect("file"))
                .expect("json");
        assert_eq!(saved.sessions["P1:G1"].reason, "no record");
        clear_fallbacks(&paths);
        assert!(fallback_agents(&paths).is_empty());
    }

    #[test]
    fn forget_agent_removes_only_that_agent_and_its_sessions() {
        let temp = tempfile::tempdir().expect("tempdir");
        let paths = crate::paths::get_gxserver_paths(Some(temp.path().to_path_buf()));
        assert!(record_fallback(&paths, "claude", "P1", "G1", "no record"));
        assert!(record_fallback(&paths, "claude", "P1", "G2", "no record"));
        assert!(record_fallback(&paths, "codex", "P1", "G3", "no rollout"));

        let mut forgotten = forget_agent(&paths, "claude");
        forgotten.sort();
        assert_eq!(
            forgotten,
            vec![
                ("P1".to_string(), "G1".to_string()),
                ("P1".to_string(), "G2".to_string()),
            ]
        );
        assert!(!session_fell_back(&paths, "P1", "G1"));
        assert!(!session_fell_back(&paths, "P1", "G2"));
        assert!(session_fell_back(&paths, "P1", "G3"));
        assert_eq!(
            fallback_agents(&paths),
            HashSet::from(["codex".to_string()])
        );
        assert!(fallbacks_path(&paths).exists());

        forget_agent(&paths, "codex");
        assert!(fallback_agents(&paths).is_empty());
        assert!(!fallbacks_path(&paths).exists());
    }

    #[test]
    fn prune_closed_fallbacks_drops_unused_agents_but_protects_capped_or_untracked_agents() {
        let temp = tempfile::tempdir().expect("tempdir");
        let paths = crate::paths::get_gxserver_paths(Some(temp.path().to_path_buf()));
        // Cap at 2 sessions so adding a 3rd evicts one claude session and marks claude capped.
        assert!(record_fallback_with_limit(
            &paths, "claude", "P1", "G1", "r", 2
        ));
        assert!(record_fallback_with_limit(
            &paths, "claude", "P1", "G2", "r", 2
        ));
        assert!(record_fallback_with_limit(
            &paths, "codex", "P1", "G3", "r", 2
        ));
        // Even if no sessions are open, claude had a session evicted so it is not dropped; codex is.
        let dropped = prune_closed_fallbacks(&paths, &HashSet::new());
        assert_eq!(dropped, vec!["codex".to_string()]);
        assert_eq!(
            fallback_agents(&paths),
            HashSet::from(["claude".to_string()])
        );
        // Uninstall (forget_agent) still removes a capped agent cleanly.
        forget_agent(&paths, "claude");
        assert!(fallback_agents(&paths).is_empty());

        // An existing file whose agent has no session entries is also never treated as unused.
        let temp2 = tempfile::tempdir().expect("tempdir");
        let paths2 = crate::paths::get_gxserver_paths(Some(temp2.path().to_path_buf()));
        let legacy = Fallbacks {
            agents: BTreeMap::from([(
                "claude".to_string(),
                FallbackRecord {
                    agent_id: "claude".to_string(),
                    reason: "old".to_string(),
                    at: "2026-11-15T00:00:00Z".to_string(),
                    sessions_capped: false,
                },
            )]),
            sessions: BTreeMap::from([(
                "P2:G9".to_string(),
                FallbackRecord {
                    agent_id: "codex".to_string(),
                    reason: "old".to_string(),
                    at: "2026-11-15T00:00:00Z".to_string(),
                    sessions_capped: false,
                },
            )]),
        };
        write_fallbacks(&paths2, &legacy);
        let dropped2 = prune_closed_fallbacks(&paths2, &HashSet::new());
        assert!(dropped2.is_empty());
        assert_eq!(
            fallback_agents(&paths2),
            HashSet::from(["claude".to_string()])
        );
    }
}
