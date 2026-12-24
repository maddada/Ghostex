//! Post-smoke/test session cleanup detection (work-items review Card 8):
//! after a smoke or test thread finishes (or after a coordinator turn that ran a smoke/test),
//! lists standalone Ghostex sessions opened during the run that are still open and any throwaway
//! `cargo xtask test-server` instances still running so nothing is left behind in the sidebar.

use std::collections::HashSet;
use std::fs;
use std::path::PathBuf;

use chrono::{DateTime, Utc};
use serde_json::Value;

use super::endpoint::session_title_of;
use super::records::{list_coordinators, list_open_threads, SessionKey};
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

/// Whether a session's title explicitly looks like a throwaway smoke or test session.
fn looks_like_throwaway_title(title: &str) -> bool {
    let lower = title.to_ascii_lowercase();
    lower.contains("smoke")
        || lower.contains("throwaway")
        || lower.starts_with("test-")
        || lower.starts_with("test ")
        || lower.contains(" test ")
        || lower.ends_with(" test")
}

fn parse_rfc3339(value: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(value)
        .ok()
        .map(|dt| dt.with_timezone(&Utc))
}

/// One standalone session left open after a smoke or test run.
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

/// Finds standalone open sessions created at or after `since_iso` (excluding coordinators, open
/// coordinator threads, and `exclude_keys`) plus any running throwaway `cargo xtask test-server`
/// instances (excluding this server itself).
pub fn find_leftovers(
    repository: &DomainRepository<'_>,
    exclude_keys: &[SessionKey],
    since_iso: Option<&str>,
) -> (Vec<LeftoverSession>, Vec<RunningTestServer>) {
    let db = repository.connection();
    let since = since_iso.and_then(parse_rfc3339);

    let mut excluded: HashSet<SessionKey> = exclude_keys.iter().cloned().collect();
    if let Ok(coords) = list_coordinators(db) {
        for coord in coords {
            excluded.insert(coord.key());
        }
    }
    if let Ok(threads) = list_open_threads(db) {
        for thread in threads {
            excluded.insert(thread.key());
        }
    }
    // Exclude resolved coordinator threads too so finished smoke threads are never re-flagged as
    // standalone leftovers (Q1132).
    if let Ok(mut stmt) = db.prepare("SELECT projectId, sessionId FROM coordinator_threads") {
        if let Ok(rows) = stmt.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        }) {
            for key in rows.flatten() {
                excluded.insert(key);
            }
        }
    }

    let mut sessions = Vec::new();
    if let Ok(rows) = repository.list_sessions_excluding_stopped(None) {
        for row in rows {
            let (Some(pid), Some(sid)) = (
                row.get("projectId").and_then(Value::as_str),
                row.get("sessionId").and_then(Value::as_str),
            ) else {
                continue;
            };
            let key = (pid.to_string(), sid.to_string());
            if excluded.contains(&key) {
                continue;
            }
            let lifecycle = effective_lifecycle_state(&row);
            // Only flag actively running leftover sessions; already sleeping/closed smoke sessions
            // are idle and previously repeated on every smoke check (Q1132).
            if lifecycle != "running" {
                continue;
            }
            let title = session_title_of(&row);
            let created_after = since.is_some_and(|cutoff| {
                row.get("createdAt")
                    .and_then(Value::as_str)
                    .and_then(parse_rfc3339)
                    .is_some_and(|created| created >= cutoff)
            });
            if since.is_some() {
                if !created_after {
                    continue;
                }
            } else if !looks_like_throwaway_title(&title) {
                continue;
            }
            let global_ref = if repository.server_id.is_empty() {
                sid.to_string()
            } else {
                create_global_session_ref(&repository.server_id, pid, sid)
            };
            sessions.push(LeftoverSession {
                global_ref,
                title: if title.is_empty() {
                    sid.to_string()
                } else {
                    title
                },
                state: lifecycle,
            });
        }
    }

    let servers = running_test_servers(&repository.server_id);
    (sessions, servers)
}

/// Formats a concise cleanup block listing any sessions or throwaway test servers left open after
/// a smoke or test run, or `None` when everything is clean.
pub fn leftover_sessions_note(
    repository: &DomainRepository<'_>,
    exclude_keys: &[SessionKey],
    since_iso: Option<&str>,
) -> Option<String> {
    let (sessions, servers) = find_leftovers(repository, exclude_keys, since_iso);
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

fn running_test_servers(own_server_id: &str) -> Vec<RunningTestServer> {
    let Some(home) = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
    else {
        return Vec::new();
    };
    let root = home.join(".local/share/agent-work/Ghostex/test-servers");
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
