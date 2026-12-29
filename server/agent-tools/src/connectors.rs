//! `ghostex-mcp connectors mcp`: the stdio MCP server every Claude and Codex session loads while
//! Connectors is on. It owns nothing: the tool list comes from gxserver
//! (`/api/listConnectorAgentTools`, the session's workspace's Composio and Executor tools) and
//! every call goes to `/api/callConnectorAgentTool` with the session it runs in, so gxserver can
//! gate it, show the approval card in that chat and run it.
//!
//! CDXC:Connectors 2026-10-16 WHY:
//! Claude Code and Codex speak newline-delimited JSON-RPC over stdio while other clients use Content-Length frames; the server answers in whichever framing the client used. Calls run on their own threads so a call waiting on the user's card (up to 30 minutes) never stops `ping`, `tools/list` or a cancellation from being answered.
//!
//! CDXC:Connectors 2026-10-17 WHY:
//! The tool list is read again only when gxserver says connectors changed: the helper holds one `/api/waitConnectorAgentTools` request, which gxserver answers on a change or after a few minutes, and sends `notifications/tools/list_changed` when the names changed. Asking every 15 seconds from every session (and every 5 while gxserver was slow) slowed all of gxserver to 15-25 second answers with about 25 sessions open (2026-10-17). When gxserver is unreachable or refuses, the helper waits longer each time, up to several minutes.

use std::collections::HashMap;
use std::io::Read;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::claude_daemon::{self, DaemonResolution, SessionsDirStamp};
use crate::link::{CallError, Link, ResolvedTarget};
use crate::stdio::McpStdio;

/// The server's name in the agents: its tools read `mcp__ghostex-connectors__<tool>`.
pub const SERVER_NAME: &str = "ghostex-connectors";

/// Longer than the 30 minutes a card may wait.
const TOOL_CALL_TIMEOUT: Duration = Duration::from_secs(35 * 60);
/// Listing may start the workspace's Executor once (its tools are kept after that).
const TOOL_LIST_TIMEOUT: Duration = Duration::from_secs(120);
/// Longer than the few minutes gxserver holds a wait for a change.
const TOOL_WAIT_TIMEOUT: Duration = Duration::from_secs(5 * 60);
/// Cheap local poll interval (known viewer liveness + `<config>/sessions` metadata only).
const DAEMON_FAST_POLL: Duration = Duration::from_secs(1);
/// Periodic full process-table scan interval for `claude attach` clients that write no session
/// record; every `tools/list` and `tools/call` also resolves live before acting.
const DAEMON_FULL_SCAN_INTERVAL: Duration = Duration::from_secs(10);

type SessionKey = (String, String, String);

struct ActiveCall {
    call_id: String,
    target: Option<ResolvedTarget>,
}

struct Server {
    link: Link,
    stdio: McpStdio,
    /// JSON-RPC request id → the call id and exact resolved target gxserver knows, for
    /// `notifications/cancelled`.
    calls: Mutex<HashMap<String, ActiveCall>>,
    /// A failed `tools/list` started a watcher that announces the tools once gxserver answers.
    watching_tools: AtomicBool,
    /// The resolved session and tool names the client was last given, to notice when either changes.
    listed: Mutex<Option<(Option<SessionKey>, Vec<String>)>>,
    /// Cached daemon attachment state shared between the daemon watcher and the gxserver wait loop
    /// so the wait loop sleeps on a condvar while unattached instead of scanning processes.
    daemon_attached: (Mutex<Option<SessionKey>>, Condvar),
    /// gxserver's connectors revision at the last list, which the wait for a change starts from.
    revision: AtomicU64,
    /// The client is not Claude Code or Codex (from `initialize`'s `clientInfo`), so tool schemas
    /// are reduced to what every model API takes ([`portable_schema`]).
    portable_schemas: AtomicBool,
}

/// Pauses between `toolList` tries inside one `tools/list` (about 15 seconds in all), for a
/// session that starts while gxserver restarts.
const TOOL_LIST_RETRY_MS: [u64; 5] = [500, 1_000, 2_000, 4_000, 8_000];
/// After that, the watcher's first pause, its longest, and how long it keeps asking.
const RETRY_FIRST: Duration = Duration::from_secs(5);
const RETRY_LONGEST: Duration = Duration::from_secs(5 * 60);
const TOOL_WATCH_FOR: Duration = Duration::from_secs(60 * 60);
/// Between two waits for a change, so a gxserver that answers at once can't spin the helper.
const WAIT_SPACING: Duration = Duration::from_secs(1);

impl Server {
    fn send(&self, message: &Value) {
        self.stdio.send(message);
    }

    fn set_daemon_attached(&self, key: Option<SessionKey>) {
        let (lock, cvar) = &self.daemon_attached;
        let mut guard = lock.lock().unwrap_or_else(PoisonError::into_inner);
        if *guard != key {
            *guard = key;
            cvar.notify_all();
        }
    }

    fn wait_until_daemon_attached(&self) {
        let (lock, cvar) = &self.daemon_attached;
        let mut guard = lock.lock().unwrap_or_else(PoisonError::into_inner);
        while guard.is_none() {
            guard = cvar.wait(guard).unwrap_or_else(PoisonError::into_inner);
        }
    }

    /// One tool list. A refusal from gxserver (Connectors is off, the session is gone, or a
    /// daemon-hosted background chat is not attached to one Ghostex chat) is an empty list: the
    /// session has no connector tools. Only an unreachable gxserver is an error.
    fn list_tools_once(&self) -> Result<(Option<SessionKey>, Value), String> {
        let target = match self.link.resolve_target() {
            Ok(target) => target,
            Err(CallError::Refused(_)) => {
                if self.link.is_claude_daemon() {
                    self.set_daemon_attached(None);
                }
                return Ok((None, json!({ "tools": [] })));
            }
            Err(error) => return Err(error.to_string()),
        };
        let key = target.session_key();
        if self.link.is_claude_daemon() {
            self.set_daemon_attached(key.clone());
        }
        match self.link.post_target(
            &target,
            "/api/listConnectorAgentTools",
            json!({}),
            TOOL_LIST_TIMEOUT,
        ) {
            Ok(result) => {
                if let Some(revision) = result.get("revision").and_then(Value::as_u64) {
                    self.revision.store(revision, Ordering::SeqCst);
                }
                let mut tools = result.get("tools").cloned().unwrap_or(json!([]));
                if self.portable_schemas.load(Ordering::SeqCst) {
                    for tool in tools.as_array_mut().into_iter().flatten() {
                        if let Some(schema) = tool.get_mut("inputSchema") {
                            *schema = portable_tool_schema(schema);
                        }
                    }
                }
                Ok((key, json!({ "tools": tools })))
            }
            Err(CallError::Refused(_)) => Ok((key, json!({ "tools": [] }))),
            Err(error) => Err(error.to_string()),
        }
    }

    fn names(tools: &Value) -> Vec<String> {
        let mut names: Vec<String> = tools
            .get("tools")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|tool| tool.get("name").and_then(Value::as_str).map(str::to_string))
            .collect();
        names.sort();
        names
    }

    /// Waits for gxserver to say connectors changed, then tells the client to list again when the
    /// tool names (or, in Claude's background daemon, the attached Ghostex chat) changed. Waits
    /// longer after each failure.
    fn watch_for_changes(self: &Arc<Self>) {
        if self.link.is_claude_daemon() {
            let server = self.clone();
            std::thread::spawn(move || {
                let mut known_viewer: Option<(u32, Option<i64>)> = None;
                let mut last_sessions_stamp: Option<Option<SessionsDirStamp>> = None;
                let mut last_full_scan: Option<Instant> = None;

                loop {
                    std::thread::sleep(DAEMON_FAST_POLL);
                    let viewer_dead = known_viewer
                        .is_some_and(|(pid, start)| !claude_daemon::viewer_still_alive(pid, start));
                    let current_stamp = server
                        .link
                        .claude_daemon_config_dir()
                        .and_then(claude_daemon::sessions_dir_stamp);
                    let sessions_changed = last_sessions_stamp
                        .as_ref()
                        .is_some_and(|prev| *prev != current_stamp);
                    let periodic_due = last_full_scan
                        .is_none_or(|last| last.elapsed() >= DAEMON_FULL_SCAN_INTERVAL);
                    if !viewer_dead && !sessions_changed && !periodic_due {
                        continue;
                    }

                    last_sessions_stamp = Some(current_stamp);
                    last_full_scan = Some(Instant::now());

                    let (current_key, next_viewer) = match server.link.resolve_daemon_session() {
                        Some(DaemonResolution::Attached(attached)) => {
                            let start = claude_daemon::process_started_at_ms(attached.viewer_pid);
                            (Some(attached.key()), Some((attached.viewer_pid, start)))
                        }
                        _ => (None, None),
                    };
                    known_viewer = next_viewer;
                    server.set_daemon_attached(current_key.clone());

                    let listed_key = {
                        let listed = server.listed.lock().unwrap_or_else(PoisonError::into_inner);
                        listed.as_ref().map(|(key, _)| key.clone())
                    };
                    if let Some(listed_key) = listed_key {
                        if current_key != listed_key {
                            server.relist_if_changed();
                        }
                    }
                }
            });
        }
        let server = self.clone();
        std::thread::spawn(move || {
            let mut pause = RETRY_FIRST;
            loop {
                if server.link.is_claude_daemon() {
                    server.wait_until_daemon_attached();
                }
                std::thread::sleep(WAIT_SPACING);
                let seen = server.revision.load(Ordering::SeqCst);
                match server.link.post(
                    "/api/waitConnectorAgentTools",
                    json!({ "revision": seen }),
                    TOOL_WAIT_TIMEOUT,
                ) {
                    Ok(result) => {
                        pause = RETRY_FIRST;
                        let now = result
                            .get("revision")
                            .and_then(Value::as_u64)
                            .unwrap_or(seen);
                        if now != seen {
                            server.relist_if_changed();
                        }
                    }
                    Err(CallError::Refused(_)) if server.link.is_claude_daemon() => {
                        server.set_daemon_attached(None);
                    }
                    Err(_) => {
                        std::thread::sleep(pause);
                        pause = (pause * 2).min(RETRY_LONGEST);
                    }
                }
            }
        });
    }

    /// Lists the tools and tells the client to list again when their names or owning chat changed.
    fn relist_if_changed(&self) {
        let Ok((key, tools)) = self.list_tools_once() else {
            return;
        };
        let next = (key, Self::names(&tools));
        let notify = {
            let mut listed = self.listed.lock().unwrap_or_else(PoisonError::into_inner);
            match listed.as_ref() {
                Some(prev) if *prev != next => {
                    let notify = prev.1 != next.1 || (!next.1.is_empty() && prev.0 != next.0);
                    *listed = Some(next);
                    notify
                }
                _ => false,
            }
        };
        if notify {
            self.send(&json!({
                "jsonrpc": "2.0",
                "method": "notifications/tools/list_changed",
            }));
        }
    }

    /// The tool list, retried while gxserver is unreachable.
    fn tools(&self) -> Result<Value, String> {
        let mut last = self.list_tools_once();
        for pause in TOOL_LIST_RETRY_MS {
            if last.is_ok() {
                break;
            }
            std::thread::sleep(Duration::from_millis(pause));
            last = self.list_tools_once();
        }
        if let Ok((key, tools)) = &last {
            *self.listed.lock().unwrap_or_else(PoisonError::into_inner) =
                Some((key.clone(), Self::names(tools)));
        }
        last.map(|(_, tools)| tools)
    }

    /// Keeps asking gxserver for the tools after a failed `tools/list`, and tells the client to
    /// list them again (`notifications/tools/list_changed`) as soon as it answers.
    fn watch_for_tools(self: &Arc<Self>) {
        if self.watching_tools.swap(true, Ordering::SeqCst) {
            return;
        }
        let server = self.clone();
        std::thread::spawn(move || {
            let started = std::time::Instant::now();
            let mut pause = RETRY_FIRST;
            while started.elapsed() < TOOL_WATCH_FOR {
                std::thread::sleep(pause);
                pause = (pause * 2).min(RETRY_LONGEST);
                if server.list_tools_once().is_ok() {
                    server.send(&json!({
                        "jsonrpc": "2.0",
                        "method": "notifications/tools/list_changed",
                    }));
                    break;
                }
            }
            server.watching_tools.store(false, Ordering::SeqCst);
        });
    }

    /// Takes note of a call, before its thread starts, so a cancellation right behind it finds it.
    fn register(&self, request_key: &str) -> String {
        let call_id = uuid::Uuid::new_v4().to_string();
        self.calls
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(
                request_key.to_string(),
                ActiveCall {
                    call_id: call_id.clone(),
                    target: None,
                },
            );
        call_id
    }

    fn call_tool(&self, request_key: &str, call_id: &str, params: &Value) -> Value {
        let name = params
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let arguments = params
            .get("arguments")
            .filter(|value| value.is_object())
            .cloned()
            .unwrap_or_else(|| json!({}));
        let (_, result) = self.link.call_with_target(
            "/api/callConnectorAgentTool",
            json!({ "tool": name, "arguments": arguments, "callId": call_id }),
            TOOL_CALL_TIMEOUT,
            &|| {
                let calls = self.calls.lock().unwrap_or_else(PoisonError::into_inner);
                calls.get(request_key).map(|c| c.call_id.as_str()) != Some(call_id)
            },
            |target| {
                let mut calls = self.calls.lock().unwrap_or_else(PoisonError::into_inner);
                if let Some(active) = calls.get_mut(request_key) {
                    if active.call_id == call_id {
                        active.target = Some(target.clone());
                    }
                }
            },
        );
        self.calls
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(request_key);
        match result {
            Ok(result) if result.get("content").is_some() => result,
            Ok(_) => {
                json!({ "content": [{ "type": "text", "text": "Ghostex returned no result." }], "isError": true })
            }
            Err(error) => json!({
                "content": [{ "type": "text", "text": format!("Ghostex could not run {name}: {error}") }],
                "isError": true,
            }),
        }
    }

    fn cancel(&self, request_key: &str) {
        let active = self
            .calls
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(request_key);
        if let Some(active) = active {
            if let Some(target) = active.target {
                let _ = self.link.post_target(
                    &target,
                    "/api/cancelConnectorAgentToolCall",
                    json!({ "callId": active.call_id }),
                    TOOL_LIST_TIMEOUT,
                );
            } else if !self.link.is_claude_daemon() {
                let _ = self.link.post(
                    "/api/cancelConnectorAgentToolCall",
                    json!({ "callId": active.call_id }),
                    TOOL_LIST_TIMEOUT,
                );
            }
        }
    }
}

/// How deep a tool schema's local `$ref`s are followed before the rest is left open.
const SCHEMA_REF_DEPTH: usize = 8;

/// A tool's `inputSchema` reduced to what every agent's model API takes.
///
/// CDXC:Connectors 2026-12-11 WHY:
/// The hub's tools carry Composio's and Executor's schemas as they come (`$schema`, `additionalProperties`, an object with empty `properties`, `$ref`/`$defs`, `const`, `type` lists). Gemini's API refuses several of these (Gemini CLI strips `$schema` and `additionalProperties` itself), and Antigravity, Grok Build and OpenCode may run Gemini or other models whose APIs are as strict. So for every client but Claude Code and Codex, whose schemas stay exactly as before, local `$ref`s are inlined, `const` becomes a one-value `enum`, a `type` list keeps its first non-null type, `default` is dropped beside `anyOf`, and `$schema`, `$id`, `$comment`, `$defs`, `definitions`, `additionalProperties` and empty `properties` are left out. Only the description of what the model may send loosens; gxserver checks nothing against it.
fn portable_tool_schema(schema: &Value) -> Value {
    portable_schema(schema, schema, 0)
}

fn portable_schema(node: &Value, root: &Value, depth: usize) -> Value {
    match node {
        Value::Array(items) => Value::Array(
            items
                .iter()
                .map(|item| portable_schema(item, root, depth))
                .collect(),
        ),
        Value::Object(map) => {
            if let Some(reference) = map.get("$ref").and_then(Value::as_str) {
                let target = reference
                    .strip_prefix('#')
                    .and_then(|pointer| root.pointer(pointer));
                return match target {
                    Some(target) if depth < SCHEMA_REF_DEPTH => {
                        let mut inlined = portable_schema(target, root, depth + 1);
                        if let (Some(text), Some(object)) = (
                            map.get("description").and_then(Value::as_str),
                            inlined.as_object_mut(),
                        ) {
                            object.insert("description".to_string(), json!(text));
                        }
                        inlined
                    }
                    _ => json!({ "type": "object" }),
                };
            }
            let has_any_of = map.contains_key("anyOf");
            let mut out = serde_json::Map::new();
            for (key, value) in map {
                match key.as_str() {
                    "$schema"
                    | "$id"
                    | "$comment"
                    | "$defs"
                    | "definitions"
                    | "additionalProperties" => {}
                    "default" if has_any_of => {}
                    "const" => {
                        out.insert("enum".to_string(), json!([value]));
                    }
                    "type" if value.is_array() => {
                        let first = value
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(Value::as_str)
                            .find(|kind| *kind != "null")
                            .unwrap_or("string");
                        out.insert("type".to_string(), json!(first));
                    }
                    "properties" => {
                        let properties: serde_json::Map<String, Value> = value
                            .as_object()
                            .into_iter()
                            .flatten()
                            .map(|(name, property)| {
                                (name.clone(), portable_schema(property, root, depth))
                            })
                            .collect();
                        if !properties.is_empty() {
                            out.insert("properties".to_string(), Value::Object(properties));
                        }
                    }
                    // Plain values (an `enum` list, `required`, `description`) are kept as they are.
                    "enum" | "required" | "description" | "title" | "examples" => {
                        out.insert(key.clone(), value.clone());
                    }
                    _ => {
                        out.insert(key.clone(), portable_schema(value, root, depth));
                    }
                }
            }
            Value::Object(out)
        }
        other => other.clone(),
    }
}

fn request_key(id: &Value) -> String {
    id.to_string()
}

fn handle(server: &Arc<Server>, message: Value) {
    let Some(object) = message.as_object() else {
        return;
    };
    let method = object
        .get("method")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let params = object.get("params").cloned().unwrap_or(Value::Null);
    let id = object.get("id").filter(|id| !id.is_null()).cloned();
    if method == "notifications/cancelled" {
        if let Some(request_id) = params.get("requestId") {
            let server = server.clone();
            let key = request_key(request_id);
            std::thread::spawn(move || server.cancel(&key));
        }
        return;
    }
    let Some(id) = id else {
        // Other notifications need no answer.
        return;
    };
    let reply = |result: Value| json!({ "jsonrpc": "2.0", "id": id, "result": result });
    match method.as_str() {
        "initialize" => {
            let client = params
                .pointer("/clientInfo/name")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_ascii_lowercase();
            server.portable_schemas.store(
                !(client.contains("claude") || client.contains("codex")),
                Ordering::SeqCst,
            );
            let protocol_version = params
                .get("protocolVersion")
                .filter(|value| !value.is_null())
                .cloned()
                .unwrap_or_else(|| json!("2024-11-05"));
            server.send(&reply(json!({
                "capabilities": { "tools": { "listChanged": true } },
                "protocolVersion": protocol_version,
                "serverInfo": { "name": SERVER_NAME, "version": env!("CARGO_PKG_VERSION") },
            })));
        }
        "ping" => server.send(&reply(json!({}))),
        "tools/list" => {
            let server = server.clone();
            std::thread::spawn(move || match server.tools() {
                Ok(tools) => server.send(&json!({ "jsonrpc": "2.0", "id": id, "result": tools })),
                // CDXC:Connectors 2026-10-16 WHY:
                // An unreachable gxserver (a session that started during a restart) is an error, not an empty list: Claude never asks for an empty list again, so the session would stay without its tools for the whole conversation. The watcher announces the tools once gxserver is back.
                Err(error) => {
                    server.send(&json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "error": {
                            "code": -32603,
                            "message": format!("Ghostex is not reachable right now, so the connector tools are not available yet ({error})."),
                        },
                    }));
                    server.watch_for_tools();
                }
            });
        }
        "tools/call" => {
            let server = server.clone();
            let key = request_key(&id);
            let call_id = server.register(&key);
            std::thread::spawn(move || {
                let result = server.call_tool(&key, &call_id, &params);
                server.send(&json!({ "jsonrpc": "2.0", "id": id, "result": result }));
            });
        }
        "resources/list" => server.send(&reply(json!({ "resources": [] }))),
        "prompts/list" => server.send(&reply(json!({ "prompts": [] }))),
        _ => server.send(&json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": { "code": -32601, "message": format!("Unknown MCP method: {method}") },
        })),
    }
}

pub fn run() {
    let server = Arc::new(Server {
        link: Link::from_env(),
        stdio: McpStdio::new(),
        calls: Mutex::new(HashMap::new()),
        watching_tools: AtomicBool::new(false),
        listed: Mutex::new(None),
        daemon_attached: (Mutex::new(None), Condvar::new()),
        revision: AtomicU64::new(0),
        portable_schemas: AtomicBool::new(false),
    });
    server.watch_for_changes();
    let mut buffer: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 8192];
    let stdin = std::io::stdin();
    let mut stdin = stdin.lock();
    loop {
        let read = match stdin.read(&mut chunk) {
            Ok(read) => read,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        };
        if read == 0 {
            break;
        }
        buffer.extend_from_slice(&chunk[..read]);
        for message in server.stdio.take_messages(&mut buffer) {
            handle(&server, message);
        }
    }
}
