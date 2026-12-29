//! The search asks one machine at a time: this computer's gxserver for its own names and messages,
//! a connected computer's for its. Every request is answered, so the model (which sends a machine
//! one request at a time) never waits on one that failed. The GPUI web build compiles this file too.
//!
//! SEE-ALSO: packages/gx-core/src/quick_access/search.rs and preview.rs (the requests),
//! server/src/search_names.rs, server/src/chat_search/, server/src/page_search/ (the answers).

use std::time::Duration;

use serde_json::{Map, Value, json};

use crate::GhostexGpuiApp;
use crate::app::gx_store::{GxRpcError, gx_rpc_with_timeout};

/// How long a computer gets to answer: a slow one only leaves its own messages out.
const SEARCH_TIMEOUT: Duration = Duration::from_secs(8);

/// The `sidebarCommand` types this file answers.
pub(crate) const QUICK_ACCESS_SEARCH_TYPES: [&str; 4] = [
    "requestSearchNames",
    "requestChatSearch",
    "requestChatPreview",
    "requestPageSearch",
];

impl GhostexGpuiApp {
    /// Answers one of [`QUICK_ACCESS_SEARCH_TYPES`]: gxserver's own answer with the request's id
    /// and machine on it, or `error` saying why there is none (`offline`, `old`, `failed`).
    pub(crate) fn gx_store_answer_quick_access_search(
        &mut self,
        command_type: &str,
        command: &Map<String, Value>,
        cx: &mut gpui::Context<Self>,
    ) {
        let (path, answer_type, fields): (_, _, &[&str]) = match command_type {
            "requestSearchNames" => (
                "/api/readSearchNames",
                "searchNamesResult",
                &["known", "work"],
            ),
            "requestChatSearch" => ("/api/searchChats", "chatSearchResult", &["query", "limit"]),
            "requestPageSearch" => (
                "/api/searchLivePages",
                "pageSearchResult",
                &["query", "limit"],
            ),
            _ => (
                "/api/readChatPreview",
                "chatPreviewResult",
                &["projectId", "sessionId", "messageId", "query"],
            ),
        };
        let params: Map<String, Value> = fields
            .iter()
            .filter_map(|field| Some((field.to_string(), command.get(*field)?.clone())))
            .collect();
        let request_id = command.get("requestId").cloned().unwrap_or(Value::Null);
        let machine_id = command
            .get("machineId")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
            .map(str::to_string);
        let target = machine_id
            .as_deref()
            .map(|machine_id| self.gpui_remote_gxserver_request_target(machine_id));
        cx.spawn(async move |this, cx| {
            let result = match target {
                Some(None) => Err("offline"),
                target => gx_rpc_with_timeout(
                    target.flatten(),
                    path,
                    Value::Object(params),
                    SEARCH_TIMEOUT,
                )
                .await
                .map_err(|error| why_unanswered(&error)),
            };
            let mut payload = match result {
                Ok(answer) if answer.is_object() => answer,
                Ok(_) => json!({ "error": "failed" }),
                Err(error) => json!({ "error": error }),
            };
            payload["type"] = json!(answer_type);
            payload["requestId"] = request_id;
            if let Some(machine_id) = machine_id {
                payload["machineId"] = json!(machine_id);
            }
            let _ = this.update(cx, |app, cx| app.quick_access_receive(payload, cx));
        })
        .detach();
    }
}

/// `old` is a gxserver from before the search, which does not know the call.
pub(crate) fn why_unanswered(error: &GxRpcError) -> &'static str {
    match error.code.as_deref() {
        Some("notFound" | "unknownEndpoint" | "methodNotAllowed") => "old",
        _ if error.unanswered => "offline",
        _ => "failed",
    }
}
