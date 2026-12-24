//! Post-smoke/test session cleanup detection (work-items review Card 8):
//! after a smoke or test thread finishes (or after a coordinator turn that ran a smoke/test),
//! lists the Ghostex sessions it opened that are still open and the throwaway `cargo xtask
//! test-server` instances it started that still run, so nothing is left behind in the sidebar.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::endpoint::session_title_of;
use super::records::{read_coordinator, read_thread, SessionKey};
use crate::domain::DomainRepository;
use crate::ids::create_global_session_ref;
use crate::presentation::effective_lifecycle_state;

const MAX_LISTED_SESSIONS: usize = 10;

/// Whether a thread title, task brief, or command looks like a smoke or test run that may open
/// throwaway sessions.
pub fn is_smoke_or_test_text(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    if [
        "smoke",
        "smoketest",
        "smoke-test",
        "test-server",
        "test server",
        "e2e",
        "qa pass",
        "verify release",
        "release check",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
    {
        return true;
    }
    let words: Vec<&str> = lower
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '-' && c != '_')
        .filter(|word| !word.is_empty())
        .collect();
    let has_test = words
        .iter()
        .any(|w| matches!(*w, "test" | "testing" | "repro" | "qa"));
    let has_target = words.iter().any(|w| {
        matches!(
            *w,
            "session"
                | "sessions"
                | "run"
                | "pass"
                | "verify"
                | "release"
                | "app"
                | "build"
                | "throwaway"
                | "gui"
        )
    });
    has_test && has_target
}

/// One session left open after the smoke or test run that opened it.
#[derive(Clone, Debug)]
pub struct LeftoverSession {
    pub global_ref: String,
    pub title: String,
    pub state: String,
}

/// One `cargo xtask test-server` instance whose recorded PID is still alive.
#[derive(Clone, Debug)]
pub struct RunningTestServer {
    pub name: String,
    pub port: u16,
    pub pid: u32,
}

/// The running sessions `opener` opened and the throwaway `cargo xtask test-server` instances it
/// started (this server itself left out).
///
/// CDXC:Coordinators 2026-12-24 WHY:
/// The report suggests closing what it lists, so it names only what `opener` itself opened. Everything created since the thread started, and every test server on the computer, used to count: reports listed an empty Codex chat the user had opened and the test servers of threads still working. A session is matched by its opener's link, a test server by the `openedBy` in its record; one without either is not named.
/// SEE-ALSO: tooling/xtask/src/test_server.rs (`openedBy`), server/src/agents/subworker_links/records.rs.
pub fn find_leftovers(
    repository: &DomainRepository<'_>,
    opener: &SessionKey,
) -> (Vec<LeftoverSession>, Vec<RunningTestServer>) {
    let db = repository.connection();
    let mut sessions = Vec::new();
    for link in crate::agents::subworker_links::list_subworker_links(db) {
        if link.is_remote() || link.opener_key() != *opener {
            continue;
        }
        let (project_id, session_id) = link.key();
        // It got a place of its own; the watcher drops its link on its next pass.
        if matches!(read_thread(db, &project_id, &session_id), Ok(Some(_)))
            || matches!(read_coordinator(db, &project_id, &session_id), Ok(Some(_)))
        {
            continue;
        }
        let Ok(Some(row)) = repository.get_session(&project_id, &session_id) else {
            continue;
        };
        // Only actively running sessions; already sleeping or closed smoke sessions are idle and
        // previously repeated on every smoke check (Q1132).
        let state = effective_lifecycle_state(&row);
        if state != "running" {
            continue;
        }
        let title = session_title_of(&row);
        sessions.push(LeftoverSession {
            global_ref: if repository.server_id.is_empty() {
                session_id.clone()
            } else {
                create_global_session_ref(&repository.server_id, &project_id, &session_id)
            },
            title: if title.is_empty() { session_id } else { title },
            state,
        });
    }
    let opened_by = create_global_session_ref(&repository.server_id, &opener.0, &opener.1);
    let servers = test_servers_root()
        .map(|root| running_test_servers(&root, &repository.server_id, &opened_by))
        .unwrap_or_default();
    (sessions, servers)
}

/// Formats a concise cleanup block listing the sessions and throwaway test servers `opener` left
/// open after a smoke or test run, or `None` when everything is clean.
pub fn leftover_sessions_note(
    repository: &DomainRepository<'_>,
    opener: &SessionKey,
) -> Option<String> {
    let (sessions, servers) = find_leftovers(repository, opener);
    if sessions.is_empty() && servers.is_empty() {
        return None;
    }
    let mut lines = Vec::new();
    if !sessions.is_empty() {
        lines.push(format!(
            "Sessions left open after this smoke/test ({}):",
            sessions.len()
        ));
        for session in sessions.iter().take(MAX_LISTED_SESSIONS) {
            lines.push(format!(
                "- {} \"{}\" ({}) - close with `ghostex agents close {}`",
                session.global_ref, session.title, session.state, session.global_ref
            ));
        }
        if sessions.len() > MAX_LISTED_SESSIONS {
            lines.push(format!(
                "- and {} more open session(s)",
                sessions.len() - MAX_LISTED_SESSIONS
            ));
        }
    }
    if !servers.is_empty() {
        lines.push(format!("Test servers still running ({}):", servers.len()));
        for server in &servers {
            lines.push(format!(
                "- {} (port {}, pid {}) - stop and remove with `cargo xtask test-server remove {}`",
                server.name, server.port, server.pid, server.name
            ));
        }
    }
    Some(lines.join("\n"))
}

fn test_servers_root() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(|home| PathBuf::from(home).join(".local/share/agent-work/Ghostex/test-servers"))
}

fn running_test_servers(
    root: &Path,
    own_server_id: &str,
    opened_by: &str,
) -> Vec<RunningTestServer> {
    let Ok(entries) = fs::read_dir(root) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for entry in entries.flatten() {
        let folder = entry.path();
        if !folder.is_dir() {
            continue;
        }
        let Ok(record_text) = fs::read_to_string(folder.join("test-server.json")) else {
            continue;
        };
        let Ok(record) = serde_json::from_str::<Value>(&record_text) else {
            continue;
        };
        if record.get("openedBy").and_then(Value::as_str) != Some(opened_by) {
            continue;
        }
        let Some(name) = record.get("name").and_then(Value::as_str) else {
            continue;
        };
        let Some(port) = record
            .get("port")
            .and_then(Value::as_u64)
            .and_then(|p| u16::try_from(p).ok())
        else {
            continue;
        };
        if !own_server_id.is_empty() {
            if let Some(home_dir) = record.get("home").and_then(Value::as_str) {
                let id_path = PathBuf::from(home_dir).join("state/gxserver/identity.json");
                if let Ok(id_text) = fs::read_to_string(id_path) {
                    if serde_json::from_str::<Value>(&id_text)
                        .ok()
                        .and_then(|v| v["serverId"].as_str().map(str::to_string))
                        .as_deref()
                        == Some(own_server_id)
                    {
                        continue;
                    }
                }
            }
        }
        let Ok(pid_text) = fs::read_to_string(folder.join("gxserver.pid")) else {
            continue;
        };
        let Ok(pid) = pid_text.trim().parse::<u32>() else {
            continue;
        };
        if pid_is_alive(pid) {
            found.push(RunningTestServer {
                name: name.to_string(),
                port,
                pid,
            });
        }
    }
    found.sort_by(|a, b| a.name.cmp(&b.name));
    found
}

#[cfg(unix)]
fn pid_is_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    unsafe { libc::kill(pid as i32, 0) == 0 }
}

#[cfg(not(unix))]
fn pid_is_alive(_pid: u32) -> bool {
    false
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::server::tests::helpers::test_app_state;
    use serde_json::json;

    /// 2026-12-24: G5hii's report listed the user's own Codex chat and other threads' servers.
    #[tokio::test]
    async fn a_report_names_only_the_sessions_its_thread_opened() {
        let temp = tempfile::tempdir().expect("temp dir");
        let state = test_app_state(crate::paths::get_gxserver_paths(Some(
            temp.path().to_path_buf(),
        )));
        let db = crate::storage::open_gxserver_database(&state.paths).expect("db");
        let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
        let project = repository
            .create_project(
                json!({"name": "Smoke", "path": temp.path()})
                    .as_object()
                    .expect("params"),
            )
            .expect("project");
        let open = |title: &str| -> SessionKey {
            let session = repository
                .create_session(
                    json!({
                        "projectId": project["projectId"], "kind": "agent", "agentId": "claude",
                        "title": title, "lifecycleState": "running",
                    })
                    .as_object()
                    .expect("params"),
                    false,
                )
                .expect("session");
            (
                session["projectId"].as_str().expect("project").to_string(),
                session["sessionId"].as_str().expect("session").to_string(),
            )
        };
        let thread = open("Smoke test the release");
        let other = open("Another thread");
        let own = open("Its smoke chat");
        let others = open("Another thread's chat");
        let users = open("Codex Session");
        use crate::agents::subworker_links::add_subworker_link;
        add_subworker_link(&db, "", &own, &thread, "").expect("link");
        add_subworker_link(&db, "", &others, &other, "").expect("link");
        let (sessions, _) = find_leftovers(&repository, &thread);
        let named: Vec<_> = sessions.iter().map(|left| left.title.as_str()).collect();
        assert_eq!(named, vec!["Its smoke chat"]);
        assert!(find_leftovers(&repository, &users).0.is_empty());
    }

    #[test]
    fn a_report_names_only_the_test_servers_its_thread_started() {
        let root = tempfile::tempdir().expect("root");
        for (name, opened_by) in [
            ("mine", Some("S7k:P1:G1")),
            ("w953", Some("S7k:P1:G2")),
            ("old", None),
        ] {
            let folder = root.path().join(name);
            fs::create_dir(&folder).expect("folder");
            let mut record = json!({"name": name, "port": 58900});
            if let Some(opened_by) = opened_by {
                record["openedBy"] = json!(opened_by);
            }
            fs::write(folder.join("test-server.json"), record.to_string()).expect("record");
            fs::write(folder.join("gxserver.pid"), std::process::id().to_string()).expect("pid");
        }
        let named: Vec<_> = running_test_servers(root.path(), "S7k", "S7k:P1:G1")
            .into_iter()
            .map(|server| server.name)
            .collect();
        assert_eq!(named, vec!["mine"]);
    }
}
