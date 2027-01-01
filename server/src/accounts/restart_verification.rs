use crate::{
    session_chat_composer::{detect_session_chat_composer_readiness, SessionChatComposerState},
    session_chat_notice::{
        classify_session_chat_terminal_notice, SESSION_CHAT_NOTICE_TRUST_PROMPT,
        SESSION_CHAT_NOTICE_USAGE_LIMIT,
    },
    session_chat_send::capture_session_terminal_text,
};
use std::{
    path::Path,
    time::{Duration, Instant},
};

/// CDXC:AgentProviders 2026-10-04 WHY:
/// When the account command dies before an agent appears (cswap refusing a flag, a missing login), the switch used to wait out its timeout and say only "has not started yet"; the last terminal lines carry the command's own error.
fn terminal_tail(screen: &str) -> Option<String> {
    let lines: Vec<&str> = screen
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    let tail = lines[lines.len().saturating_sub(3)..].join(" · ");
    if tail.is_empty() {
        return None;
    }
    Some(tail.chars().take(400).collect())
}

/// The session a switch is waiting on.
pub(crate) struct AccountReadyTarget<'a> {
    pub project_id: &'a str,
    pub session_id: &'a str,
    pub zmx_name: &'a str,
    /// The session's folders are remembered as trusted (session_chat_trust_memory.rs).
    pub accept_remembered_trust: bool,
}

/// How long an accepted trust prompt gets to close before it is accepted again.
const TRUST_ANSWER_RETRY: Duration = Duration::from_secs(4);

/// CDXC:AgentProviders 2026-10-14 WHY:
/// Every cswap account is its own Claude profile with its own list of trusted folders, so a session switched to an account that never ran in its folder opens on Claude's "trust this folder" prompt. Ghostex accepts that prompt for remembered folders only from its screen-detection funnel, which nothing ran while this check waited, so the prompt sat there until the 30-second check gave up and the switch failed with "its input box is not ready" (the remembered answer was typed the same millisecond, on G7v5a twice and on the throwaway G9ubo on 2026-10-13). The check now accepts a remembered folder's prompt itself, under the funnel's own claim so it is typed once (`accept_remembered_trust_once` in session_chat_trust_memory.rs).
async fn accept_remembered_trust(target: &AccountReadyTarget<'_>, agent: &str) {
    crate::session_chat_trust_memory::accept_remembered_trust_once(
        target.project_id,
        target.session_id,
        target.zmx_name,
        agent,
    )
    .await;
}

enum StartFailure {
    /// A switch onto this computer's own login started on default home, and that login itself is
    /// signed out: the switch succeeded and the chat now shows the computer's own Sign in card.
    OwnLoginSignedOut,
    Failed(String),
}

/// Why the switched-to agent refused to start, once its Native host reported it. It never opens a
/// channel then, so waiting on would only end in "has not started yet" (GitHub #1772).
fn failed_start(
    target: &AccountReadyTarget<'_>,
    expected_identity: Option<&str>,
) -> Option<StartFailure> {
    let error = crate::acp::startup_error::get(target.project_id, target.session_id)?;
    if error.is_auth {
        if expected_identity.is_none() {
            return Some(StartFailure::OwnLoginSignedOut);
        }
        return Some(StartFailure::Failed(
            "The selected account's login has expired. Sign in to it again in Settings > Accounts, then try again."
                .to_string(),
        ));
    }
    let first = crate::acp::startup_error::first_line_for_log(&error.message);
    let who = if expected_identity.is_some() {
        "The selected account"
    } else {
        "This computer's login"
    };
    Some(StartFailure::Failed(format!(
        "{who} could not start: {first}"
    )))
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum ObservedLogin {
    Identity(String),
    DefaultHome,
    Unknown,
}

/// The login of the agent the switch started: `None` while no new agent of this kind runs in the
/// session. When `expect_default_home` is true, verifies the process runs against the default
/// provider home rather than a cswap/xswap slot.
async fn observe_new_login(
    zmx_name: &str,
    agent: &str,
    home_dir: &Path,
    previous_process_id: Option<i64>,
    expect_default_home: bool,
) -> Option<ObservedLogin> {
    let name = zmx_name.to_string();
    let home = home_dir.to_path_buf();
    let provider = agent.to_string();
    tokio::task::spawn_blocking(move || {
        let identities =
            crate::zmx::read_zmx_session_process_identities(std::slice::from_ref(&name), &home)
                .ok()?;
        let process = identities.get(&name)?;
        let pid = process
            .process_id
            .filter(|pid| Some(*pid) != previous_process_id)?;
        if process.agent_id.as_deref() != Some(provider.as_str()) {
            return None;
        }
        if expect_default_home {
            return Some(
                match super::process_login::uses_default_home(pid, &provider, &home) {
                    Some(true) => ObservedLogin::DefaultHome,
                    Some(false) => ObservedLogin::Identity(String::new()),
                    None => ObservedLogin::Unknown,
                },
            );
        }
        Some(
            match super::process_login::identity(pid, &provider, &home) {
                Some(identity) => ObservedLogin::Identity(identity),
                None => ObservedLogin::Unknown,
            },
        )
    })
    .await
    .ok()
    .flatten()
}

fn is_expected_login(agent: &str, expected_identity: &str, identity: &str) -> bool {
    super::launch::agent_provider(agent, None).is_some_and(|provider| {
        super::codex_identity::identity_matches(provider, expected_identity, identity)
    })
}

/// Pid, parent and command line of the shared Codex `root` and what is below it, without the
/// commands it runs for its chats.
fn shared_codex_rows(root: i64) -> Vec<(i64, i64, String)> {
    #[cfg(unix)]
    {
        let rows = crate::zmx::process_tree_rows_below(&[root]);
        let id = |pid: i64| u32::try_from(pid).unwrap_or_default();
        let table: Vec<_> = rows
            .iter()
            .map(|row| (id(row.pid()), id(row.ppid()), row.command()))
            .collect();
        let own = crate::acp::shared_codex_processes::without_commands(&table, id(root), |pid| {
            super::process_login::environment_value(pid.into(), "ZMX_SESSION").flatten()
        });
        rows.iter()
            .filter(|row| own.contains(&id(row.pid())))
            .map(|row| (row.pid(), row.ppid(), row.command().to_string()))
            .collect()
    }
    #[cfg(not(unix))]
    {
        let _ = root;
        Vec::new()
    }
}

/// Check a live Non-CLI (`acp-host`) session's readiness and child login identity.
/// Returns `None` when no new Non-CLI host is connected yet (or when `childPid` still belongs to
/// the old process being replaced), and `Some((snapshot, login_identity))` once a new Non-CLI
/// child process is running.
async fn observe_new_acp_login(
    project_id: &str,
    session_id: &str,
    zmx_name: &str,
    agent: &str,
    home_dir: &Path,
    previous_process_id: Option<i64>,
    expect_default_home: bool,
) -> Option<(serde_json::Value, ObservedLogin)> {
    let project = project_id.to_string();
    let session = session_id.to_string();
    let name = zmx_name.to_string();
    let home = home_dir.to_path_buf();
    let provider = agent.to_string();
    tokio::task::spawn_blocking(move || {
        let snap = crate::acp::channel::channel_state_fresh(&project, &session)?;
        if crate::acp::shared_codex_processes::agent_run(&snap)? == previous_process_id.unwrap_or(0)
        {
            return None;
        }
        // A shared Codex stands below no session; its own tree holds the wrapper and the Codex.
        let child_pid = crate::acp::shared_codex_processes::agent_process(&snap)?;
        let shared = snap.pointer("/sharedAgent/codexPid").is_some();
        let tree = if shared {
            Some(shared_codex_rows(child_pid))
        } else {
            crate::zmx::read_zmx_session_tree(&name)
                .ok()
                .flatten()
                .map(|tree| {
                    tree.processes
                        .into_iter()
                        .map(|row| (row.pid, row.ppid, row.command))
                        .collect()
                })
        };
        // Walk the session's zmx process tree starting at `child_pid` so wrappers like `cswap` /
        // `xswap` resolve to the actual child `claude` / `codex` process whose env holds
        // `CLAUDE_CONFIG_DIR` / `CODEX_HOME`, falling back to `child_pid` itself when `exec`'d.
        let mut candidate_pids: Vec<i64> = Vec::new();
        let mut child_is_account_wrapper = false;
        if let Some(rows) = tree {
            let mut queue = std::collections::VecDeque::from([child_pid]);
            let mut seen = std::collections::HashSet::new();
            let mut agent_pids = Vec::new();
            let mut other_pids = Vec::new();
            while let Some(pid) = queue.pop_front() {
                if !seen.insert(pid) {
                    continue;
                }
                if let Some((.., command)) = rows.iter().find(|row| row.0 == pid) {
                    let lower = command.to_ascii_lowercase();
                    if pid == child_pid
                        && (lower.contains("cswap")
                            || lower.contains("claude-swap")
                            || lower.contains("xswap")
                            || lower.contains("codex-swap"))
                    {
                        child_is_account_wrapper = true;
                    }
                    let matches_agent = match provider.as_str() {
                        "claude" => lower.contains("claude") && !lower.contains("claude-swap"),
                        "codex" => lower.contains("codex") && !lower.contains("codex-swap"),
                        "grok" => lower.contains("grok"),
                        _ => false,
                    };
                    if matches_agent {
                        agent_pids.push(pid);
                    } else {
                        other_pids.push(pid);
                    }
                }
                for child in rows.iter().filter(|row| row.1 == pid) {
                    queue.push_back(child.0);
                }
            }
            // If `child_pid` is still the `cswap` / `xswap` wrapper and the inner `claude` /
            // `codex` process has not appeared yet, do NOT read the wrapper's own env (which lacks
            // `CLAUDE_CONFIG_DIR` / `CODEX_HOME` and would falsely match the default login). Keep
            // polling until the inner agent child appears.
            if child_is_account_wrapper && agent_pids.is_empty() {
                return Some((snap, ObservedLogin::Unknown));
            }
            // Prefer deeper actual agent processes (inside cswap/xswap) before the wrapper pid.
            agent_pids.reverse();
            candidate_pids.extend(agent_pids);
            if !child_is_account_wrapper {
                candidate_pids.extend(other_pids);
            }
        }
        if !child_is_account_wrapper && !candidate_pids.contains(&child_pid) {
            candidate_pids.push(child_pid);
        }
        if expect_default_home {
            if child_is_account_wrapper {
                return Some((snap, ObservedLogin::Identity(String::new())));
            }
            let observed = candidate_pids
                .into_iter()
                .find_map(|pid| super::process_login::uses_default_home(pid, &provider, &home))
                .map_or(ObservedLogin::Unknown, |default| {
                    if default {
                        ObservedLogin::DefaultHome
                    } else {
                        ObservedLogin::Identity(String::new())
                    }
                });
            return Some((snap, observed));
        }
        let observed = candidate_pids
            .into_iter()
            .find_map(|pid| super::process_login::identity(pid, &provider, &home))
            .map_or(ObservedLogin::Unknown, ObservedLogin::Identity);
        Some((snap, observed))
    })
    .await
    .ok()
    .flatten()
}

fn observed_matches(
    agent: &str,
    expected_identity: Option<&str>,
    observed: &ObservedLogin,
) -> bool {
    match (expected_identity, observed) {
        (Some(expected), ObservedLogin::Identity(identity)) => {
            is_expected_login(agent, expected, identity)
        }
        (None, ObservedLogin::DefaultHome) => true,
        _ => false,
    }
}

/// Whether the agent the switch started runs on the selected login, whatever its screen shows.
pub(crate) async fn runs_on_selected_login(
    project_id: &str,
    session_id: &str,
    zmx_name: &str,
    agent: &str,
    expected_identity: Option<&str>,
    home_dir: &Path,
    previous_process_id: Option<i64>,
) -> bool {
    let expect_default = expected_identity.is_none();
    if let Some((_, observed)) = observe_new_acp_login(
        project_id,
        session_id,
        zmx_name,
        agent,
        home_dir,
        previous_process_id,
        expect_default,
    )
    .await
    {
        return observed_matches(agent, expected_identity, &observed);
    }
    observe_new_login(
        zmx_name,
        agent,
        home_dir,
        previous_process_id,
        expect_default,
    )
    .await
    .is_some_and(|observed| observed_matches(agent, expected_identity, &observed))
}

/// CDXC:AgentProviders 2026-09-11 DECISION:
/// User: verify the new process's account identity and ready input before marking a switch successful or sending its continuation dot.
/// The live process's configured login is the evidence: the saved account binding and shared transcript folder can both still describe a different account.
/// CDXC:AgentProviders 2026-11-01 WHY:
/// A login verified to be the selected account that opens on Claude's usage-limit chooser has switched: that account is at its limit, and the chooser is its own live prompt, not the previous login's repaint. Waiting for the input box there failed the switch with "its input box is not ready" and kept the old account recorded while Claude ran on the new one (account 4 to account 5 at its 7d limit, 2026-11-01). The switch now succeeds and the chat shows the new account's limit card; an automatic switch's continuation dot keeps waiting for the input box as before.
pub(crate) async fn wait_for_account_ready(
    target: AccountReadyTarget<'_>,
    agent: &str,
    expected_identity: Option<&str>,
    home_dir: &Path,
    previous_process_id: Option<i64>,
    timeout_ms: u64,
    cancelled: &(dyn Fn() -> bool + Send + Sync),
) -> Result<(), String> {
    let zmx_name = target.zmx_name;
    let expect_default = expected_identity.is_none();
    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    let mut reason = if expect_default {
        "This computer's login has not started yet.".to_string()
    } else {
        "The selected account has not started yet.".to_string()
    };
    let mut saw_agent = false;
    let mut trust_answered_at: Option<Instant> = None;
    loop {
        if cancelled() {
            return Err("The account switch was cancelled.".to_string());
        }
        match failed_start(&target, expected_identity) {
            Some(StartFailure::OwnLoginSignedOut) => return Ok(()),
            Some(StartFailure::Failed(reason)) => return Err(reason),
            None => {}
        }
        if let Some((acp_snap, acp_observed)) = observe_new_acp_login(
            target.project_id,
            target.session_id,
            zmx_name,
            agent,
            home_dir,
            previous_process_id,
            expect_default,
        )
        .await
        {
            saw_agent = true;
            if observed_matches(agent, expected_identity, &acp_observed) {
                if let Some(fatal) = acp_snap
                    .get("fatalError")
                    .and_then(serde_json::Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    return Err(fatal.to_string());
                }
                let exited = acp_snap
                    .get("childExited")
                    .and_then(serde_json::Value::as_bool)
                    == Some(true);
                // CDXC:AgentProviders 2026-12-05 WHY:
                // A Native agent's `working` is set only by a turn it is running, so it proves the agent is up, not that it is still starting. The check used to wait for `working` to clear, and the Win PM coordinator, busy with a turn as soon as its new host came up, stayed busy past the 30 seconds: the switch failed with "waiting for the Native agent to finish initializing" (2026-12-05 00:32:46 UTC) while it already ran on the selected login, and only Retry finished it. A running host on the selected login is ready; an automatic switch's "." still waits for the input box (continuation.rs).
                if cancelled() {
                    return Err("The account switch was cancelled.".to_string());
                }
                if !exited {
                    return Ok(());
                }
                reason = if expect_default {
                    "This computer's login started, but its Native agent stopped.".to_string()
                } else {
                    "The selected account started, but its Native agent stopped.".to_string()
                };
            } else {
                match acp_observed {
                    ObservedLogin::Unknown => {
                        reason = "Could not verify the new Native agent process's account login."
                            .to_string();
                    }
                    _ => {
                        return Err(if expect_default {
                            "The agent did not start on this computer's login.".to_string()
                        } else {
                            "The agent started with a different login than the selected account."
                                .to_string()
                        });
                    }
                }
            }
            if Instant::now() >= deadline {
                return Err(reason);
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
            continue;
        }
        let observation = observe_new_login(
            zmx_name,
            agent,
            home_dir,
            previous_process_id,
            expect_default,
        )
        .await;
        if let Some(observed) = observation {
            saw_agent = true;
            if observed_matches(agent, expected_identity, &observed) {
                if let Some(screen) = capture_session_terminal_text(zmx_name).await {
                    let notice = classify_session_chat_terminal_notice(Some(agent), &screen);
                    if (notice
                        .as_ref()
                        .is_some_and(|notice| notice.usage_limit_chooser())
                        || (expect_default
                            && notice.as_ref().is_some_and(|notice| {
                                notice.kind
                                    == crate::session_chat_notice::SESSION_CHAT_NOTICE_LOGIN_EXPIRED
                            })))
                        && !cancelled()
                    {
                        return Ok(());
                    }
                    // A resumed transcript can repaint the old account's usage limit. The switch already suppresses that replay.
                    let notice =
                        notice.filter(|notice| notice.kind != SESSION_CHAT_NOTICE_USAGE_LIMIT);
                    let composer = detect_session_chat_composer_readiness(
                        Some(agent),
                        &screen,
                        notice.as_ref(),
                    );
                    if composer.state == SessionChatComposerState::Ready && !cancelled() {
                        return Ok(());
                    }
                    let trust_prompt = notice
                        .as_ref()
                        .is_some_and(|notice| notice.kind == SESSION_CHAT_NOTICE_TRUST_PROMPT);
                    if target.accept_remembered_trust
                        && trust_prompt
                        && trust_answered_at.is_none_or(|at| at.elapsed() >= TRUST_ANSWER_RETRY)
                        && !cancelled()
                    {
                        trust_answered_at = Some(Instant::now());
                        accept_remembered_trust(&target, agent).await;
                    }
                    let who = if expect_default {
                        "This computer's login"
                    } else {
                        "The selected account"
                    };
                    // The folder question is the user's to answer, and the chat shows it as a card.
                    if trust_prompt {
                        reason = format!("{who} started, but it asks whether to trust this folder. Answer the folder question in the chat to continue.");
                        tokio::time::sleep(Duration::from_millis(250)).await;
                        if Instant::now() >= deadline {
                            return Err(reason);
                        }
                        continue;
                    }
                }
                let who = if expect_default {
                    "This computer's login"
                } else {
                    "The selected account"
                };
                reason = format!("{who} started, but it is not ready for messages. Check the chat for a sign-in or setup question.");
            } else {
                match observed {
                    ObservedLogin::Unknown => {
                        reason =
                            "Could not verify the new agent process's account login.".to_string();
                    }
                    _ => {
                        return Err(if expect_default {
                            "The agent did not start on this computer's login.".to_string()
                        } else {
                            "The agent started with a different login than the selected account."
                                .to_string()
                        });
                    }
                }
            }
        }
        if Instant::now() >= deadline {
            if !saw_agent {
                if let Some(tail) = capture_session_terminal_text(zmx_name)
                    .await
                    .and_then(|screen| terminal_tail(&screen))
                {
                    let who = if expect_default {
                        "This computer's login"
                    } else {
                        "The selected account"
                    };
                    reason = format!("{who} did not start. The agent said: {tail}");
                }
            }
            return Err(reason);
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}
