use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::ghostex_cli::args::{parse_json_value, Flags};
use crate::ghostex_cli::rpc::{ghostex_home, project_id_from_global_ref, CliError, CliResult};
use crate::ghostex_cli::sessions;
use crate::ghostex_cli::sessions::{js_coalesce, js_string, js_template, js_truthy};

/*
CDXC:Cli 2026-07-13:
Faithful port of the Node CLI's session selector surface: the global alias
cache written after every printed live list, and the alias / id / globalRef /
provider-session-name / title / project:title selector resolution shared by
attach, focus, and every cross-session action. Error strings match the Node
CLI byte-for-byte.
*/

fn cli_dir() -> PathBuf {
    ghostex_home().join("cli")
}

fn session_alias_cache_path() -> PathBuf {
    cli_dir().join("session-aliases.json")
}

/// writeSessionAliasCache: the human sessions CLI uses global aliases from the
/// last printed live list so follow-up commands such as `ghostex a 2` and
/// `ghostex k 4` target the rows the user just saw.
///
/// CDXC:Cli 2026-12-03 WHY: a failed write only loses the aliases, never the verb that listed the sessions. Codex's sandbox refuses writes outside the chat's folder (Windows: "Access is denied. (os error 5)"), and `ghostex sessions` inside it stopped there instead of printing the list. Like the summary memo (`summary_memo.rs`), the cache is skipped, with no other place tried.
pub fn write_session_alias_cache(cache: &Value) {
    let Ok(text) = serde_json::to_string_pretty(cache) else {
        return;
    };
    if std::fs::create_dir_all(cli_dir()).is_ok() {
        let _ = std::fs::write(session_alias_cache_path(), text);
    }
}

/// readSessionAliasCache: missing/unreadable/invalid cache files are simply
/// absent (the Node CLI swallows those errors).
pub fn read_session_alias_cache() -> Option<Value> {
    let text = std::fs::read_to_string(session_alias_cache_path()).ok()?;
    if text.is_empty() {
        return None;
    }
    parse_json_value(&text)
}

/// sessionSelectorFromArgs: None models the Node CLI's empty-string selector.
pub fn session_selector_from_args(rest: &[String], flags: &Flags) -> Option<String> {
    let selector = flags
        .text("sessionId")
        .or_else(|| flags.text("selector"))
        .or_else(|| flags.text("session"))
        .or_else(|| flags.text("sessionTitle"))
        .or_else(|| flags.text("target"))
        .or_else(|| rest.first().cloned())
        .unwrap_or_default()
        .trim()
        .to_string();
    if selector.is_empty() {
        None
    } else {
        Some(selector)
    }
}

pub fn resolve_cli_session_selector(selector: &str, flags: &Flags) -> CliResult<Value> {
    /*
     * CDXC:Cli 2026-05-23-13:18:
     * Cross-session CLI actions need the same id/title/project:title selector
     * behavior as attach/focus so agents can address another visible sidebar
     * thread without knowing its raw runtime id.
     */
    if let Some(session) = find_open_by_global_ref(selector, flags) {
        return Ok(session);
    }
    let session_list = sessions::fetch_session_list(flags, false)?;
    resolve_one_listed_session(selector, &session_list, flags)
}

/// One session among the live ones, else among the closed ones too, for a verb that can resume a
/// closed session (a coordinator's `reopen`, `agents send`).
///
/// CDXC:Coordinators 2026-10-01 WHY: coordinators close finished threads and later reopen or message them, so these verbs must find a closed session. Live sessions are matched first because a title or alias selector that names one live session today must not turn ambiguous when an old closed session shares its title.
pub fn resolve_live_or_closed_session(selector: &str, flags: &Flags) -> CliResult<Value> {
    if let Some(session) = find_open_by_global_ref(selector, flags) {
        return Ok(session);
    }
    let live = sessions::fetch_session_list(flags, false)?;
    if !resolve_listed_sessions(selector, &live, flags)?.is_empty() {
        return resolve_one_listed_session(selector, &live, flags);
    }
    let mut with_closed = flags.clone();
    with_closed.insert_bool("includeStopped", true);
    // One closed session named by an id is found without listing every closed session.
    if let Some(session) = find_one_by_id(selector, &with_closed) {
        return Ok(session);
    }
    let all = sessions::fetch_session_list(&with_closed, false)?;
    resolve_one_listed_session(selector, &all, flags)
}

/// resolveOneListedSession: exactly one match or an error listing candidates.
pub fn resolve_one_listed_session(
    selector: &str,
    sessions: &[Value],
    flags: &Flags,
) -> CliResult<Value> {
    let matches = resolve_listed_sessions(selector, sessions, flags)?;
    if matches.len() == 1 {
        return Ok(matches[0].clone());
    }
    if matches.is_empty() {
        return Err(CliError::Other(format!(
            "No matching session found for \"{selector}\". Run \"ghostex sessions\" or \"gx sessions\" to list sessions."
        )));
    }
    Err(CliError::Other(format!(
        "Multiple sessions matched \"{selector}\":\n{}",
        format_session_matches(&matches)
    )))
}

pub(crate) fn resolve_listed_sessions<'a>(
    selector: &str,
    sessions: &'a [Value],
    flags: &Flags,
) -> CliResult<Vec<&'a Value>> {
    resolve_listed_sessions_with_cache(selector, sessions, flags, &read_session_alias_cache)
}

fn resolve_listed_sessions_with_cache<'a>(
    selector: &str,
    sessions: &'a [Value],
    flags: &Flags,
    cache_loader: &dyn Fn() -> Option<Value>,
) -> CliResult<Vec<&'a Value>> {
    /*
     * CDXC:Cli 2026-09-24 DECISION:
     * The user asked that every id the sidebar's Copy Details block shows reads a thread, so a
     * pasted `combined-session:<project>:<session>` Session ID, a `<project>:<session>` Routing
     * ID and an Agent Session ID resolve like the global ref, zmx name and title already did.
     */
    let trimmed_selector = selector.trim();
    let normalized_selector = trimmed_selector
        .strip_prefix("combined-session:")
        .unwrap_or(trimmed_selector);
    if normalized_selector.is_empty() {
        return Err(CliError::Other(
            "Provide a session alias, id, provider session name, title, or project:title selector."
                .to_string(),
        ));
    }
    /*
     * CDXC:Cli 2026-06-04-03:20:
     * Bare G session ids can repeat across projects. Honor --project-id when a
     * caller has inventory context, and keep unscoped duplicates ambiguous so
     * the CLI does not silently attach to a different zmx session than the
     * user selected.
     */
    let scoped_sessions = project_scoped_sessions(sessions, flags);
    if normalized_selector
        .chars()
        .all(|character| character.is_ascii_digit())
    {
        let alias: f64 = normalized_selector.parse().unwrap_or(f64::NAN);
        let cache = cache_loader();
        let cached_session_id: Option<Value> = cache
            .as_ref()
            .and_then(|cache| cache.get("sessions"))
            .and_then(Value::as_array)
            .and_then(|list| {
                list.iter()
                    .find(|session| session.get("alias").and_then(Value::as_f64) == Some(alias))
            })
            .and_then(|session| session.get("sessionId"))
            .cloned();
        if js_truthy(cached_session_id.as_ref()) {
            if let Some(live_session) = scoped_sessions
                .iter()
                .find(|session| session.get("sessionId") == cached_session_id.as_ref())
            {
                return Ok(vec![*live_session]);
            }
        }
        let live_alias_match = scoped_sessions
            .iter()
            .find(|session| session.get("alias").and_then(Value::as_f64) == Some(alias));
        return Ok(live_alias_match
            .map(|session| vec![*session])
            .unwrap_or_default());
    }
    if let Some(matches) = id_rule_matches(normalized_selector, &scoped_sessions, flags) {
        return Ok(matches);
    }
    if let Some(project_separator_index) = normalized_selector.find(':') {
        if project_separator_index > 0 {
            let project_selector = normalized_selector[..project_separator_index]
                .trim()
                .to_lowercase();
            let title_selector = normalized_selector[project_separator_index + 1..]
                .trim()
                .to_lowercase();
            let project_filtered: Vec<&Value> = scoped_sessions
                .iter()
                .filter(|session| {
                    session
                        .get("projectName")
                        .and_then(Value::as_str)
                        .map(|name| name.to_lowercase() == project_selector)
                        .unwrap_or(false)
                        || session
                            .get("projectPath")
                            .and_then(Value::as_str)
                            .map(|path| path.to_lowercase().contains(&project_selector))
                            .unwrap_or(false)
                })
                .copied()
                .collect();
            return Ok(rank_session_title_matches(
                &project_filtered,
                &title_selector,
            ));
        }
    }
    Ok(rank_session_title_matches(
        &scoped_sessions,
        &normalized_selector.to_lowercase(),
    ))
}

/// The matches of the first id rule that matches anything: the session id, the global ref, the
/// Routing ID (`project:session`), the agent session id, then the zmx name. `None` when none does,
/// and the title rules decide. gxserver's `/api/findSessions` serves a superset of every rule here
/// (domain/repository/session_find.rs); change both together.
fn id_rule_matches<'a>(
    selector: &str,
    sessions: &[&'a Value],
    flags: &Flags,
) -> Option<Vec<&'a Value>> {
    let exact_id_matches: Vec<&Value> = sessions
        .iter()
        .filter(|session| session.get("sessionId").and_then(Value::as_str) == Some(selector))
        .copied()
        .collect();
    if !exact_id_matches.is_empty() {
        return Some(narrow_short_ref_matches(exact_id_matches, flags));
    }
    if let Some(exact_global_ref) = sessions
        .iter()
        .find(|session| session.get("globalRef").and_then(Value::as_str) == Some(selector))
    {
        return Some(vec![*exact_global_ref]);
    }
    // A session moved to another project still answers to the ref it had before
    // (server/src/no_project/moved_refs.rs).
    if let Some(moved) = sessions.iter().find(|session| {
        session
            .get("previousGlobalRefs")
            .and_then(Value::as_array)
            .is_some_and(|refs| refs.iter().any(|old| old.as_str() == Some(selector)))
    }) {
        return Some(vec![*moved]);
    }
    if let Some((project_id, session_id)) = selector.split_once(':') {
        let routed: Vec<&Value> = sessions
            .iter()
            .filter(|session| {
                session_project_id(session) == project_id
                    && session.get("sessionId").and_then(Value::as_str) == Some(session_id)
            })
            .copied()
            .collect();
        if !routed.is_empty() {
            return Some(routed);
        }
    }
    let agent_session_matches: Vec<&Value> = sessions
        .iter()
        .filter(|session| session.get("agentSessionId").and_then(Value::as_str) == Some(selector))
        .copied()
        .collect();
    if !agent_session_matches.is_empty() {
        return Some(agent_session_matches);
    }
    /*
     * CDXC:Cli 2026-05-28-10:55:
     * Terminals export GHOSTEX_SESSION_ID as the provider persistence name
     * (for example `g-0527-090339`). Resolve that id before falling back to
     * title matching so generate-title and agent orchestration can target the
     * current pane reliably.
     */
    let provider_matches = rank_provider_session_matches(sessions, selector);
    if !provider_matches.is_empty() {
        return Some(provider_matches);
    }
    None
}

/// The one session an id-like selector names, from the few rows gxserver finds for it, when that
/// is exactly what the whole list would resolve it to; `None` sends the caller to the whole list.
///
/// CDXC:Cli 2026-11-10 WHY: the whole list with closed sessions is 10,034 rows here
/// (domain/repository/session_find.rs). The id rules come before the title rules and each is a
/// filter, so over rows that hold every id match they pick exactly what they pick over the whole
/// list. Only a single match is taken here: an alias, a title, no match and several matches go
/// through the whole list, so their sessions and messages (which number the list) stay as they were.
pub fn find_one_by_id(selector: &str, flags: &Flags) -> Option<Value> {
    let candidates = id_selector_candidates(selector, flags)?;
    let matches = id_rule_matches(
        normalized_selector(selector),
        &project_scoped_sessions(&candidates, flags),
        flags,
    )?;
    (matches.len() == 1).then(|| matches[0].clone())
}

/// The open session a full global ref names, without listing every open session; `None` sends the
/// caller to its usual list, which also words the errors.
///
/// CDXC:Cli 2026-12-29 WHY: agents name each other by global ref (`agents send`, `coordinator
/// status --coordinator`), and each such command listed every open session to find that one row
/// (the numbers are at `onlySessions` in server/route_http/sessions.rs).
///
/// Only for a ref of the computer the flags name: the lookup follows the ref to its own computer,
/// while the list stays on the flags' computer and answers that it has no such session.
pub fn find_open_by_global_ref(selector: &str, flags: &Flags) -> Option<Value> {
    let selector = selector.trim();
    if !crate::ghostex_cli::rpc::is_gxserver_global_session_ref(selector)
        || selector.split(':').next() != flags_server_id(flags).as_deref()
    {
        return None;
    }
    find_one_by_id(selector, flags).filter(|session| !is_stopped_session(session))
}

/// The server id of the computer `flags` name, when that needs no question to a gxserver: this
/// computer's, or a `--computer` given by its id.
fn flags_server_id(flags: &Flags) -> Option<String> {
    let set = |value: Option<String>| {
        value
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
    };
    let server =
        set(flags.text("server")).or_else(|| set(std::env::var("GHOSTEX_GXSERVER_SERVER").ok()));
    if server.is_some_and(|server| server != "local") {
        return None;
    }
    set(flags.text("computer")).or_else(crate::ghostex_cli::rpc::local_gxserver_server_id)
}

/// `find_one_by_id` for a caller that applies its own rules first: the candidate rows, or `None`
/// for a selector only the whole list can resolve (empty, or an alias).
pub(crate) fn id_selector_candidates(selector: &str, flags: &Flags) -> Option<Vec<Value>> {
    let normalized = normalized_selector(selector);
    if normalized.is_empty()
        || normalized
            .chars()
            .all(|character| character.is_ascii_digit())
    {
        return None;
    }
    sessions::fetch_selector_candidates(selector.trim(), flags)
}

/// `id_rule_matches` over `sessions` after the `--project-id` scope, for a caller holding rows.
pub(crate) fn id_rule_matches_in<'a>(
    selector: &str,
    sessions: &'a [Value],
    flags: &Flags,
) -> Option<Vec<&'a Value>> {
    id_rule_matches(
        normalized_selector(selector),
        &project_scoped_sessions(sessions, flags),
        flags,
    )
}

/// Whether a CLI inventory session row is stopped (closed), as opposed to open (running or idle).
pub(crate) fn is_stopped_session(session: &Value) -> bool {
    ["status", "lifecycleState"]
        .iter()
        .any(|key| session.get(*key).and_then(Value::as_str) == Some("stopped"))
}

/// Narrow ambiguous short-ref (`sessionId`) matches: prefer open (running or idle/sleeping)
/// sessions over stopped ones, and within that pool prefer sessions in the current project
/// (caller's Ghostex session env, else current working directory).
///
/// CDXC:Cli 2026-12-06 WHY: GitHub #985: a short session ref (`G…`) can collide with a stopped
/// session in another project (or an open session in another project). Preferring open sessions
/// first and the current project first avoids refusing or picking a stopped session in another
/// project, while leaving ties across two other projects ambiguous.
pub fn narrow_short_ref_matches<'a>(matches: Vec<&'a Value>, flags: &Flags) -> Vec<&'a Value> {
    if matches.len() <= 1 {
        return matches;
    }
    let open: Vec<&Value> = matches
        .iter()
        .copied()
        .filter(|session| !is_stopped_session(session))
        .collect();
    let pool = if !open.is_empty() { open } else { matches };
    if pool.len() <= 1 || targets_other_server(flags) {
        return pool;
    }
    let current = current_project_matches(&pool);
    if !current.is_empty() {
        return current;
    }
    pool
}

fn targets_other_server(flags: &Flags) -> bool {
    flags.contains("computer")
        || flags.text("server").is_some_and(|server| {
            let trimmed = server.trim();
            !trimmed.is_empty() && trimmed != "local"
        })
}

fn current_project_matches<'a>(pool: &[&'a Value]) -> Vec<&'a Value> {
    if let Some(global_ref) = env_non_empty("GHOSTEX_GLOBAL_SESSION_REF") {
        let parts: Vec<&str> = global_ref.split(':').collect();
        if parts.len() == 3 && !parts[0].is_empty() && !parts[1].is_empty() {
            let (caller_server, caller_project) = (parts[0], parts[1]);
            let matched: Vec<&Value> = pool
                .iter()
                .copied()
                .filter(|session| {
                    session_project_id(session) == caller_project
                        && session_server_matches(session, caller_server)
                })
                .collect();
            if !matched.is_empty() {
                return matched;
            }
        }
    }
    if let Some(native_id) = env_non_empty("GHOSTEX_NATIVE_SESSION_ID") {
        if let Some((caller_project, _)) = native_id.split_once(':') {
            let caller_project = caller_project.trim();
            if !caller_project.is_empty() {
                let matched: Vec<&Value> = pool
                    .iter()
                    .copied()
                    .filter(|session| session_project_id(session) == caller_project)
                    .collect();
                if !matched.is_empty() {
                    return matched;
                }
            }
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        let normalized_cwd = normalize_path(&cwd);
        let mut best_depth: usize = 0;
        let mut best: Vec<&Value> = Vec::new();
        for session in pool {
            let raw_path = session
                .get("projectPath")
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or_default();
            if raw_path.is_empty() {
                continue;
            }
            let project_path = normalize_path(Path::new(raw_path));
            if !normalized_cwd.starts_with(&project_path) {
                continue;
            }
            let depth = project_path.components().count();
            if depth > best_depth {
                best_depth = depth;
                best.clear();
                best.push(*session);
            } else if depth == best_depth {
                best.push(*session);
            }
        }
        if !best.is_empty() {
            return best;
        }
    }
    Vec::new()
}

fn session_server_matches(session: &Value, caller_server: &str) -> bool {
    match session.get("globalRef").and_then(Value::as_str) {
        Some(global_ref) => match global_ref.split(':').next() {
            Some(server) if !server.is_empty() => server == caller_server,
            _ => true,
        },
        None => true,
    }
}

fn env_non_empty(key: &str) -> Option<String> {
    std::env::var(key)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

fn normalize_path(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// The selector as the rules read it: trimmed, without a Copy Details `combined-session:` prefix.
fn normalized_selector(selector: &str) -> &str {
    let trimmed = selector.trim();
    trimmed.strip_prefix("combined-session:").unwrap_or(trimmed)
}

pub(crate) fn project_scoped_sessions<'a>(sessions: &'a [Value], flags: &Flags) -> Vec<&'a Value> {
    let project_id = flags
        .text("projectId")
        .unwrap_or_default()
        .trim()
        .to_string();
    if project_id.is_empty() {
        return sessions.iter().collect();
    }
    sessions
        .iter()
        .filter(|session| session_project_id(session) == project_id)
        .collect()
}

fn session_project_id(session: &Value) -> String {
    let global_ref_project = session
        .get("globalRef")
        .and_then(Value::as_str)
        .and_then(project_id_from_global_ref)
        .map(Value::String);
    js_string(js_coalesce(&[
        session.get("projectId"),
        global_ref_project.as_ref(),
    ]))
    .trim()
    .to_string()
}

fn rank_provider_session_matches<'a>(sessions: &[&'a Value], selector: &str) -> Vec<&'a Value> {
    let normalized_selector = selector.trim();
    if normalized_selector.is_empty() {
        return Vec::new();
    }

    if let Some(slash_index) = normalized_selector.find('/') {
        if slash_index > 0 {
            let provider = normalized_selector[..slash_index].trim().to_lowercase();
            let provider_session_name = normalized_selector[slash_index + 1..].trim();
            if provider.is_empty() || provider_session_name.is_empty() {
                return Vec::new();
            }
            return sessions
                .iter()
                .filter(|session| {
                    session
                        .get("provider")
                        .and_then(Value::as_str)
                        .map(|value| value.to_lowercase() == provider)
                        .unwrap_or(false)
                        && session.get("providerSessionName").and_then(Value::as_str)
                            == Some(provider_session_name)
                })
                .copied()
                .collect();
        }
    }

    sessions
        .iter()
        .filter(|session| {
            session.get("providerSessionName").and_then(Value::as_str) == Some(normalized_selector)
        })
        .copied()
        .collect()
}

fn rank_session_title_matches<'a>(sessions: &[&'a Value], selector: &str) -> Vec<&'a Value> {
    let exact: Vec<&Value> = sessions
        .iter()
        .filter(|session| {
            session
                .get("title")
                .and_then(Value::as_str)
                .map(|title| title.to_lowercase() == selector)
                .unwrap_or(false)
                || session
                    .get("displayTitle")
                    .and_then(Value::as_str)
                    .map(|title| title.to_lowercase() == selector)
                    .unwrap_or(false)
        })
        .copied()
        .collect();
    if !exact.is_empty() {
        return exact;
    }
    sessions
        .iter()
        .filter(|session| {
            session
                .get("title")
                .and_then(Value::as_str)
                .map(|title| title.to_lowercase().contains(selector))
                .unwrap_or(false)
                || session
                    .get("displayTitle")
                    .and_then(Value::as_str)
                    .map(|title| title.to_lowercase().contains(selector))
                    .unwrap_or(false)
        })
        .copied()
        .collect()
}

fn format_session_matches(sessions: &[&Value]) -> String {
    sessions
        .iter()
        .map(|session| {
            format!(
                "{}. {} - {}",
                js_template(session.get("alias")),
                js_template(session.get("projectName")),
                js_template(js_coalesce(&[
                    session.get("displayTitle"),
                    session.get("title"),
                ]))
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// limitTextLines: keep only the trailing `lines` lines (JS `slice(-lines)`
/// after a /\r?\n/ split); non-finite or non-positive counts return the text
/// unchanged.
pub fn limit_text_lines(text: &str, lines: f64) -> String {
    if !lines.is_finite() || lines <= 0.0 {
        return text.to_string();
    }
    let parts: Vec<&str> = text
        .split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
        .collect();
    let requested = lines.trunc();
    let count = if requested >= parts.len() as f64 {
        parts.len()
    } else {
        requested as usize
    };
    parts[parts.len() - count..].join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ghostex_cli::args::parse_args;
    use serde_json::json;

    fn fixture_sessions() -> Vec<Value> {
        vec![
            json!({
                "alias": 1, "sessionId": "G1", "globalRef": "S1:P1:G1", "projectId": "P1",
                "projectName": "Alpha", "projectPath": "/dev/alpha", "provider": "zmx",
                "providerSessionName": "g-0601-000001", "title": "Fix login bug",
                "displayTitle": "● Fix login bug",
            }),
            json!({
                "alias": 2, "sessionId": "G2", "globalRef": "S1:P1:G2", "projectId": "P1",
                "projectName": "Alpha", "projectPath": "/dev/alpha", "provider": "zmx",
                "providerSessionName": "g-0601-000002", "title": "Ship release",
            }),
            json!({
                "alias": 3, "sessionId": "G3", "globalRef": "S1:P2:G3", "projectId": "P2",
                "projectName": "Beta", "projectPath": "/dev/beta", "provider": "zmx",
                "providerSessionName": "g-0601-000003", "title": "Fix login bug",
            }),
        ]
    }

    fn no_cache() -> Option<Value> {
        None
    }

    fn resolve<'a>(
        selector: &str,
        sessions: &'a [Value],
        flags: &Flags,
    ) -> CliResult<Vec<&'a Value>> {
        resolve_listed_sessions_with_cache(selector, sessions, flags, &no_cache)
    }

    #[test]
    fn selector_from_args_precedence_and_emptiness() {
        let parsed = parse_args(&[
            "--session-id".to_string(),
            "G9".to_string(),
            "positional".to_string(),
        ]);
        assert_eq!(
            session_selector_from_args(&parsed.rest, &parsed.flags),
            Some("G9".to_string())
        );
        let parsed = parse_args(&["  first  ".to_string()]);
        assert_eq!(
            session_selector_from_args(&parsed.rest, &parsed.flags),
            Some("first".to_string())
        );
        let parsed = parse_args(&[]);
        assert_eq!(
            session_selector_from_args(&parsed.rest, &parsed.flags),
            None
        );
    }

    #[test]
    fn resolves_exact_id_and_global_ref() {
        let sessions = fixture_sessions();
        let flags = Flags::default();
        let matches = resolve("G2", &sessions, &flags).expect("ok");
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0]["sessionId"], json!("G2"));
        let matches = resolve("S1:P2:G3", &sessions, &flags).expect("ok");
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0]["sessionId"], json!("G3"));
    }

    #[test]
    fn resolves_provider_session_names() {
        let sessions = fixture_sessions();
        let flags = Flags::default();
        let matches = resolve("g-0601-000002", &sessions, &flags).expect("ok");
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0]["sessionId"], json!("G2"));
        let matches = resolve("zmx/g-0601-000003", &sessions, &flags).expect("ok");
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0]["sessionId"], json!("G3"));
        assert!(resolve("tmux/g-0601-000003", &sessions, &flags)
            .expect("ok")
            .is_empty());
    }

    #[test]
    fn resolves_titles_and_project_scoped_titles() {
        let sessions = fixture_sessions();
        let flags = Flags::default();
        // exact-title match across projects stays ambiguous
        let matches = resolve("Fix login bug", &sessions, &flags).expect("ok");
        assert_eq!(matches.len(), 2);
        // project:title narrows it
        let matches = resolve("beta:fix login", &sessions, &flags).expect("ok");
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0]["sessionId"], json!("G3"));
        // substring match
        let matches = resolve("ship", &sessions, &flags).expect("ok");
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0]["sessionId"], json!("G2"));
        // displayTitle also matches
        let matches = resolve("● Fix login bug", &sessions, &flags).expect("ok");
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0]["sessionId"], json!("G1"));
    }

    #[test]
    fn project_id_flag_scopes_sessions() {
        let sessions = fixture_sessions();
        let parsed = parse_args(&["--project-id".to_string(), "P2".to_string()]);
        let matches = resolve("Fix login bug", &sessions, &parsed.flags).expect("ok");
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0]["sessionId"], json!("G3"));
    }

    #[test]
    fn alias_selector_prefers_cache_then_live_alias() {
        let sessions = fixture_sessions();
        let flags = Flags::default();
        let cache = json!({
            "sessions": [ { "alias": 2, "sessionId": "G3" } ],
        });
        let loader = move || Some(cache.clone());
        let matches =
            resolve_listed_sessions_with_cache("2", &sessions, &flags, &loader).expect("ok");
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0]["sessionId"], json!("G3"));
        // without a cache the live alias wins
        let matches = resolve("2", &sessions, &flags).expect("ok");
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0]["sessionId"], json!("G2"));
        // unknown alias resolves to nothing
        assert!(resolve("9", &sessions, &flags).expect("ok").is_empty());
    }

    #[test]
    fn resolve_one_error_messages_match_node() {
        let sessions = fixture_sessions();
        let flags = Flags::default();
        let error = resolve_one_listed_session("nope-xyz", &sessions, &flags).expect_err("err");
        assert_eq!(
            error.to_string(),
            "No matching session found for \"nope-xyz\". Run \"ghostex sessions\" or \"gx sessions\" to list sessions."
        );
        let error =
            resolve_one_listed_session("Fix login bug", &sessions, &flags).expect_err("err");
        assert_eq!(
            error.to_string(),
            "Multiple sessions matched \"Fix login bug\":\n1. Alpha - ● Fix login bug\n3. Beta - Fix login bug"
        );
        let error = resolve_one_listed_session("   ", &sessions, &flags).expect_err("err");
        assert_eq!(
            error.to_string(),
            "Provide a session alias, id, provider session name, title, or project:title selector."
        );
    }

    #[test]
    fn limit_text_lines_matches_node_slice() {
        assert_eq!(limit_text_lines("a\nb\nc", 2.0), "b\nc");
        assert_eq!(limit_text_lines("a\r\nb\r\nc", 2.0), "b\nc");
        assert_eq!(limit_text_lines("a\nb\nc", 10.0), "a\nb\nc");
        assert_eq!(limit_text_lines("a\nb\nc", 0.0), "a\nb\nc");
        assert_eq!(limit_text_lines("a\nb\nc", -1.0), "a\nb\nc");
        assert_eq!(limit_text_lines("a\nb\nc", f64::NAN), "a\nb\nc");
        assert_eq!(limit_text_lines("a\nb\nc", 2.9), "b\nc");
    }
}
