//! What the agent-tool routes do: list a session's connector tools, run one (the call route is
//! async because it may wait on a card), cancel a waiting call, and read or change a workspace's
//! Ask/Allow/Never rules.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::time::{Duration, Instant};

use serde_json::{json, Map, Value};

use crate::domain::DomainStateError;
use crate::server::AppState;

use super::super::api::{failed, workspace_param};
use super::calls::blocking;
use super::rules::{self, Rule};
use super::rules_by_app;

/// How long a workspace's tool list is reused while nothing about its connectors changed.
const TOOLS_FRESH_FOR: Duration = Duration::from_secs(60);
/// How long a helper waits for a new read when no connector changed since the last one.
const RENEW_WITHIN: Duration = Duration::from_millis(if cfg!(test) { 100 } else { 5_000 });
/// How long `waitConnectorAgentTools` holds a request before answering anyway.
const WAIT_AT_MOST: Duration = Duration::from_secs(4 * 60);

/// Each workspace's tools, with the revision and time they were read.
#[derive(Default)]
struct ToolLists {
    kept: Mutex<HashMap<String, (u64, Instant, Vec<Value>)>>,
    /// Held while a workspace's tools are read.
    reading: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
}

impl ToolLists {
    /// The kept tools and whether they are still new, unless a connector changed after they were
    /// read and before `asked_at`.
    fn kept(&self, workspace: &str, asked_at: u64) -> Option<(Vec<Value>, bool)> {
        self.kept
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(workspace)
            .filter(|(read_at, _, _)| *read_at >= asked_at)
            .map(|(_, at, tools)| (tools.clone(), at.elapsed() < TOOLS_FRESH_FOR))
    }

    fn fresh(&self, workspace: &str, asked_at: u64) -> Option<Vec<Value>> {
        self.kept(workspace, asked_at)
            .and_then(|(tools, fresh)| fresh.then_some(tools))
    }

    /// The tools kept for `workspace`, or what the blocking `read` finds. `None` when it panicked.
    ///
    /// CDXC:Connectors 2026-12-30 WHY:
    /// Every chat's helper asks at once after a start and after each change (about 140 here on
    /// 2026-12-29), and each asked Executor or the main computer itself, holding a blocking thread
    /// until it answered. One reads, the others wait for its answer without a thread. The read
    /// keeps the turn even when the helper that started it gives up, so no second one starts. A
    /// service that hangs must not hold up every chat: with nothing changed since the last read,
    /// they get that one's tools after a few seconds.
    async fn get(
        &'static self,
        workspace: &str,
        revision: fn() -> u64,
        read: impl FnOnce() -> Vec<Value> + Send + 'static,
    ) -> Option<Vec<Value>> {
        let asked_at = revision();
        let last = match self.kept(workspace, asked_at) {
            Some((tools, true)) => return Some(tools),
            Some((tools, false)) => Some(tools),
            None => None,
        };
        let new = self.read_in_turn(workspace, asked_at, revision, read);
        match last {
            Some(last) => tokio::time::timeout(RENEW_WITHIN, new)
                .await
                .unwrap_or(Some(last)),
            None => new.await,
        }
    }

    async fn read_in_turn(
        &'static self,
        workspace: &str,
        asked_at: u64,
        revision: fn() -> u64,
        read: impl FnOnce() -> Vec<Value> + Send + 'static,
    ) -> Option<Vec<Value>> {
        let turn = Arc::clone(
            self.reading
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .entry(workspace.to_string())
                .or_default(),
        );
        let turn = turn.lock_owned().await;
        if let Some(tools) = self.fresh(workspace, asked_at) {
            return Some(tools);
        }
        let workspace = workspace.to_string();
        blocking(move || {
            let _turn = turn;
            let read_at = revision();
            let tools = read();
            self.kept
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(workspace, (read_at, Instant::now(), tools.clone()));
            tools
        })
        .await
    }
}

/// `/api/listConnectorAgentTools`: the tools a session's agents get from its workspace's
/// connectors (`{ name, description, inputSchema }` each), and the revision to wait past for the
/// next change.
pub(crate) async fn list_connector_agent_tools(
    state: Arc<AppState>,
    params: Map<String, Value>,
) -> Result<Value, DomainStateError> {
    static TOOLS: LazyLock<ToolLists> = LazyLock::new(ToolLists::default);
    let stopped = || DomainStateError::corrupt_state("Connectors stopped unexpectedly.");
    let for_session = Arc::clone(&state);
    let session = blocking(move || super::session::resolve_cached(&for_session, &params))
        .await
        .ok_or_else(stopped)??;
    let revision = super::revision::tools_revision();
    let (for_read, workspace) = (Arc::clone(&state), session.workspace.clone());
    let tools = TOOLS
        .get(
            &session.workspace,
            super::revision::tools_revision,
            move || {
                // This computer's own connectors, or the main computer's (connectors/main_computer/),
                // and this computer's own connections to services' MCP servers (connectors/servers/).
                let mut tools = super::super::main_computer::workspace_tools(&for_read, &workspace);
                tools.extend(super::super::servers::hub_tools(
                    &for_read.paths,
                    &workspace,
                ));
                tools
            },
        )
        .await
        .ok_or_else(stopped)?;
    blocking(move || {
        let tools = super::super::space_apps::listed(&state, &session, tools)?;
        Ok(json!({ "workspaceId": session.workspace, "tools": tools, "revision": revision }))
    })
    .await
    .ok_or_else(stopped)?
}

/// `/api/waitConnectorAgentTools`: answers once any workspace's connectors changed since
/// `revision`, after a few minutes, or when gxserver stops (a held request would keep its
/// shutdown waiting), with the revision then.
pub(crate) async fn wait_connector_agent_tools(
    state: &AppState,
    params: Map<String, Value>,
) -> Value {
    let seen = params.get("revision").and_then(Value::as_u64).unwrap_or(0);
    let shutdown = state.shutdown_tx.subscribe();
    json!({ "revision": super::revision::wait_past(seen, WAIT_AT_MOST, shutdown).await })
}

/// `/api/callConnectorAgentTool`: runs one (`tool`, `arguments`, `callId`) and returns its MCP
/// result.
pub(crate) async fn call_connector_agent_tool(
    state: Arc<AppState>,
    params: Map<String, Value>,
) -> Value {
    super::calls::call(&state, params).await
}

/// `/api/cancelConnectorAgentToolCall`: the agent stopped a call (`callId`) of its session (the
/// route puts the caller's in); its card goes away.
pub(crate) fn cancel_connector_agent_tool_call(
    state: &AppState,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let text = |key: &str| params.get(key).and_then(Value::as_str).unwrap_or_default();
    Ok(json!({
        "cancelled": super::cards::cancel_call(
            state,
            text("projectId"),
            text("sessionId"),
            text("callId"),
        )
    }))
}

/// The workspace's rules as `/api/readConnectors` shows them.
pub(crate) fn connector_rules(state: &AppState, workspace: &str) -> Value {
    rules_view(state, workspace, &rules::load(&state.paths, workspace))
}

fn rules_view(state: &AppState, workspace: &str, rules: &rules::WorkspaceRules) -> Value {
    json!({
        "workspaceId": workspace,
        "default": rules.default.unwrap_or(Rule::Ask),
        "tools": rules.tools,
        // The same rules by app, as Settings lists them.
        "apps": rules_by_app::list(&state.paths, workspace, rules),
    })
}

/// `/api/readConnectorRules`: what the workspace does with calls that change something.
pub(crate) fn read_connector_rules(
    state: &AppState,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let workspace = workspace_param(state, params)?;
    Ok(rules_view(
        state,
        &workspace,
        &rules::load(&state.paths, &workspace),
    ))
}

/// `/api/setConnectorRule`: `rule` (`ask`, `allow`, `never`, or `default` to drop a tool's own
/// rule) for `tool`, or for every call when `tool` is absent or `all`.
pub(crate) fn set_connector_rule(
    state: &AppState,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let workspace = workspace_param(state, params)?;
    let tool = params
        .get("tool")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|tool| !tool.is_empty() && !tool.eq_ignore_ascii_case("all"));
    let rule_text = params
        .get("rule")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let rule = match rule_text.trim().to_ascii_lowercase().as_str() {
        "default" => None,
        other => Some(
            Rule::parse(other)
                .ok_or_else(|| failed("Pick a rule: ask, allow, never, or default.".to_string()))?,
        ),
    };
    let rules = rules::set(&state.paths, &workspace, tool, rule).map_err(failed)?;
    Ok(rules_view(state, &workspace, &rules))
}

/// `/api/setConnectorAppRule`: `rule` `allow` lets everything in `app` (its key in the rules'
/// `apps`) run, except what keeps asking (whole_app.rs); `default` takes that back, and with
/// `tools: true` also the app's tools set to Allow.
pub(crate) fn set_connector_app_rule(
    state: &AppState,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let workspace = workspace_param(state, params)?;
    let text = |key: &str| {
        params
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default()
    };
    let now = rules::load(&state.paths, &workspace);
    let app = rules_by_app::list(&state.paths, &workspace, &now)
        .into_iter()
        .map(|entry| entry.app)
        .find(|app| app.key == text("app"))
        .ok_or_else(|| failed("That app isn't in this workspace's rules anymore.".to_string()))?;
    let rules = match text("rule") {
        "allow" => rules::allow_app(&state.paths, &workspace, app),
        "default" => {
            let with_tools = params.get("tools").and_then(Value::as_bool) == Some(true);
            rules::take_back_app(
                &state.paths,
                &workspace,
                &app.key,
                with_tools.then_some(app.prefix.as_str()),
            )
        }
        _ => Err("Pick a rule: allow or default.".to_string()),
    }
    .map_err(failed)?;
    Ok(rules_view(state, &workspace, &rules))
}

#[cfg(test)]
mod tests {
    use super::super::super::list_retry::Retries;
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering::SeqCst};
    use std::sync::mpsc;

    fn lists() -> &'static ToolLists {
        Box::leak(Box::default())
    }

    fn named(name: &str) -> Vec<Value> {
        vec![json!({ "name": name })]
    }

    #[tokio::test]
    async fn helpers_that_ask_at_once_share_one_lookup() {
        static REVISION: AtomicU64 = AtomicU64::new(1);
        static READS: AtomicU64 = AtomicU64::new(0);
        let lists = lists();
        let ask = |workspace: &'static str| {
            lists.get(
                workspace,
                || REVISION.load(SeqCst),
                move || {
                    READS.fetch_add(1, SeqCst);
                    std::thread::sleep(Duration::from_millis(100));
                    // Reading can announce a change itself; who asked before it takes this answer.
                    REVISION.fetch_add(1, SeqCst);
                    named(workspace)
                },
            )
        };
        for reads in 1..=2 {
            let all: Vec<_> = (0..140).map(|_| tokio::spawn(ask("home"))).collect();
            for one in all {
                assert_eq!(one.await.unwrap(), Some(named("home")));
            }
            assert_eq!(READS.load(SeqCst), reads, "one lookup after each change");
        }
        assert_eq!(ask("work").await, Some(named("work")));
        assert_eq!(READS.load(SeqCst), 3);
    }

    #[tokio::test]
    async fn a_helper_that_gives_up_starts_no_second_lookup() {
        static READS: AtomicU64 = AtomicU64::new(0);
        let lists = lists();
        let (answer, answered) = mpsc::channel::<()>();
        let slow = lists.get(
            "home",
            || 1,
            move || {
                READS.fetch_add(1, SeqCst);
                let _ = answered.recv();
                named("home")
            },
        );
        assert!(tokio::time::timeout(Duration::from_millis(50), slow)
            .await
            .is_err());
        let next = tokio::spawn(lists.get(
            "home",
            || 1,
            || {
                READS.fetch_add(1, SeqCst);
                named("again")
            },
        ));
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(READS.load(SeqCst), 1);
        answer.send(()).unwrap();
        assert_eq!(next.await.unwrap(), Some(named("home")));
        assert_eq!(READS.load(SeqCst), 1);
    }

    #[tokio::test]
    async fn a_service_that_hangs_holds_up_nobody_who_has_a_list() {
        static READS: AtomicU64 = AtomicU64::new(0);
        let lists = lists();
        let old = Instant::now() - TOOLS_FRESH_FOR;
        lists
            .kept
            .lock()
            .unwrap()
            .insert("home".to_string(), (1, old, named("last")));
        let (open, never) = mpsc::channel::<()>();
        let never = Arc::new(Mutex::new(never));
        let ask = || {
            let never = Arc::clone(&never);
            lists.get(
                "home",
                || 1,
                move || {
                    READS.fetch_add(1, SeqCst);
                    let _ = never.lock().unwrap().recv();
                    named("new")
                },
            )
        };
        for _ in 0..2 {
            let (one, other) = tokio::join!(ask(), ask());
            assert_eq!((one, other), (Some(named("last")), Some(named("last"))));
        }
        assert_eq!(READS.load(SeqCst), 1);
        drop(open);
    }

    #[tokio::test]
    async fn a_change_announced_during_a_lookup_costs_no_second_full_wait() {
        const FULL: Duration = Duration::from_millis(600);
        static REVISION: AtomicU64 = AtomicU64::new(1);
        static READS: AtomicU64 = AtomicU64::new(0);
        static RETRIES: Retries = Retries::new(Duration::from_secs(60), Duration::from_secs(60));
        let lists = lists();
        let (_silent, executor) = mpsc::channel::<()>();
        let executor = Arc::new(Mutex::new(executor));
        let ask = || {
            let executor = Arc::clone(&executor);
            lists.get(
                "home",
                || REVISION.load(SeqCst),
                move || {
                    if READS.fetch_add(1, SeqCst) == 0 {
                        // Executor's first state is announced while its tools are awaited.
                        REVISION.fetch_add(1, SeqCst);
                    }
                    let within = RETRIES.patience("executor", FULL);
                    assert!(executor.lock().unwrap().recv_timeout(within).is_err());
                    RETRIES.ask_again("executor", || true);
                    named("others")
                },
            )
        };
        let started = Instant::now();
        let first = tokio::spawn(ask());
        while REVISION.load(SeqCst) == 1 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        let later: Vec<_> = (0..20).map(|_| tokio::spawn(ask())).collect();
        assert_eq!(first.await.unwrap(), Some(named("others")));
        for one in later {
            assert_eq!(one.await.unwrap(), Some(named("others")));
        }
        assert_eq!(READS.load(SeqCst), 2, "the change is looked up once more");
        assert!(started.elapsed() < FULL * 2 - FULL / 4);
        RETRIES.stop();
    }
}
