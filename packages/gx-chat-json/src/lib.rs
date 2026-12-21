//! The phone's JSON surface of the Ghostex chat core, which the WebAssembly build
//! (`packages/gx-chat-wasm`) carries into the app's hidden WebView.
//!
//! The surface is [`JsonChatCore`] plus the handle-free [`retained_snapshot_key`] and
//! [`account_usage_columns`] helpers, with JSON strings at the boundary (shapes: `event_json.rs`,
//! `context_json.rs`, `effect_json.rs`, and their TypeScript spelling in
//! `apps/mobile/app/src/chat/rust/core-types.ts`). Nothing here decides anything about chat;
//! it parses, calls the core, and serializes.
//!
//! Every call catches a panic and answers `{"error": {"code": "panic", ...}}` rather than unwinding
//! into the host. A core that panicked stays refused afterwards, because its state may be
//! half-applied; the desktop host disables a panicked chat the same way. The wasm build aborts on a
//! panic instead (wasm32 cannot unwind), so its page treats a trap as the end of every core in it.
//!
//! CDXC:SessionChat 2026-10-28 SEE-ALSO: gx-chat-wasm wraps this crate in a C ABI for the hidden
//! WebView core (docs/2026-10-23/mobile-ota/webview-core/PLAN.md). Until 2026-10-28 the UniFFI
//! binding `packages/gx-chat-mobile` carried it too; the user chose to remove that native core
//! (apps/mobile/app/src/chat/rust/wasm-core/bridge.ts).

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::Mutex;

use ghostex_gx_chat_core::query::{answer_query, Query};
use ghostex_gx_chat_core::session::persistence::storage_key;
use ghostex_gx_chat_core::ChatCore;
use serde_json::{json, Value};

mod context_json;
mod effect_json;
mod event_json;

#[cfg(target_arch = "wasm32")]
pub use context_json::seed_entropy;

/// One chat session's brain.
pub struct JsonChatCore {
    inner: Mutex<Inner>,
}

struct Inner {
    core: ChatCore,
    /// Set when a call panicked; every later call is refused.
    panicked: bool,
}

impl JsonChatCore {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(Inner {
                core: ChatCore::new(),
                panicked: false,
            }),
        }
    }

    /// Applies one event; returns the effects as a JSON array, or a JSON error.
    pub fn handle(&self, event_json: &str, context_json: &str) -> String {
        self.run(|core| {
            let event = event_json::parse(event_json).map_err(|m| error("badEvent", &m))?;
            let context = context_json::parse(context_json).map_err(|m| error("badContext", &m))?;
            Ok(effect_json::encode_all(core.handle(event, context)))
        })
    }

    /// The drained frame envelope as JSON, with `nextWakeMs` measured at `now_ms`.
    ///
    /// A negative `last_revision` means the host holds no document, so the snapshot ships.
    pub fn frame_at(&self, last_revision: i64, now_ms: f64) -> String {
        self.run(|core| {
            let last = u64::try_from(last_revision).unwrap_or(u64::MAX);
            serde_json::to_string(&core.frame_at(last, now_ms))
                .map_err(|e| error("serialize", &e.to_string()))
        })
    }

    /// Milliseconds until the earliest armed deadline, or `None` (also after a panic).
    pub fn next_wake_ms(&self) -> Option<u64> {
        self.read(|core| core.next_wake_ms()).flatten()
    }

    /// The current publish revision (0 after a panic).
    pub fn revision(&self) -> u64 {
        self.read(|core| core.revision()).unwrap_or_default()
    }

    /// Makes the next frame ship every channel whole. Returns `{}` or a JSON error.
    pub fn forget_sent(&self) -> String {
        self.run(|core| {
            core.forget_sent();
            Ok("{}".to_string())
        })
    }

    /// A fresh id from the core's request counter (0 after a panic, which the core never hands out).
    pub fn allocate_request_id(&self) -> u64 {
        self.read(|core| core.allocate_request_id())
            .unwrap_or_default()
    }

    /// One of the pure helpers (`composerReferences`, `composerKeyIntent`, `referenceMenu`,
    /// `transcriptMenu`, `sendBlockedToast`, `insertAnswerAttachments`, `removeChatReference`,
    /// `renderVisual`, `speakableSegments`, `speakableMarkdown`), answered from the current state.
    pub fn query(&self, name: &str, arguments_json: &str) -> String {
        self.run(|core| {
            let query = Query::from_wire(name)
                .ok_or_else(|| error("unknownQuery", &format!("no helper named {name:?}")))?;
            let arguments: Vec<Value> = serde_json::from_str(arguments_json)
                .map_err(|e| error("badArguments", &e.to_string()))?;
            answer_query(core.state(), core.context(), query, &arguments)
                .ok_or_else(|| error("badArguments", &format!("{name} refused these arguments")))
        })
    }
}

impl Default for JsonChatCore {
    fn default() -> Self {
        Self::new()
    }
}

impl JsonChatCore {
    /// Runs a string-answering call under the panic guard.
    fn run(&self, call: impl FnOnce(&mut ChatCore) -> Result<String, String>) -> String {
        let mut inner = self
            .inner
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if inner.panicked {
            return error("panic", "This chat core panicked earlier and was disabled.");
        }
        let outcome = catch_unwind(AssertUnwindSafe(|| call(&mut inner.core)));
        match outcome {
            Ok(Ok(json)) | Ok(Err(json)) => json,
            Err(payload) => {
                inner.panicked = true;
                error("panic", &panic_message(payload.as_ref()))
            }
        }
    }

    /// Runs a value-answering call under the same guard; `None` when refused or panicked.
    fn read<T>(&self, call: impl FnOnce(&mut ChatCore) -> T) -> Option<T> {
        let mut inner = self
            .inner
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if inner.panicked {
            return None;
        }
        match catch_unwind(AssertUnwindSafe(|| call(&mut inner.core))) {
            Ok(value) => Some(value),
            Err(_) => {
                inner.panicked = true;
                None
            }
        }
    }
}

/// `JSON.stringify([machineId, projectId, sessionId])`, the retained-transcript record key the
/// host passes back as `start`'s `config.retainedKey`.
pub fn retained_snapshot_key(machine_id: &str, project_id: &str, session_id: &str) -> String {
    storage_key(machine_id, project_id, session_id)
}

/// The panel's compact usage columns for every account in an `agentAccounts` JSON answer.
/// This stateless call needs no chat handle; `now_ms` is the host's epoch milliseconds.
pub fn account_usage_columns(answer_json: &str, now_ms: f64) -> String {
    let outcome = catch_unwind(|| {
        if !now_ms.is_finite() || now_ms.abs() > 8_640_000_000_000_000.0 {
            return error(
                "badArguments",
                "nowMs must be a finite epoch-millisecond date.",
            );
        }
        let answer: Value = match serde_json::from_str(answer_json) {
            Ok(answer) => answer,
            Err(e) => return error("badArguments", &e.to_string()),
        };
        ghostex_gx_chat_core::menus::native_accounts::account_usage_columns(
            &answer,
            ghostex_gx_chat_core::ChatContext::at(now_ms).now_millis(),
        )
        .to_string()
    });
    outcome.unwrap_or_else(|payload| error("panic", &panic_message(payload.as_ref())))
}

/// The Limits view's cards for a JSON array of account rows (each with its `usage` windows),
/// closest to a limit first. Stateless; `now_ms` is the host's epoch milliseconds.
pub fn limits_cards(rows_json: &str, now_ms: f64) -> String {
    limits_cards_in_order(rows_json, "[]", now_ms)
}

/// `limits_cards` in the user's saved order: `order_json` is the computer's `limitsOrder` (a JSON
/// array of card keys); cards it does not name come after, closest to a limit first.
pub fn limits_cards_in_order(rows_json: &str, order_json: &str, now_ms: f64) -> String {
    let outcome = catch_unwind(|| {
        if !now_ms.is_finite() || now_ms.abs() > 8_640_000_000_000_000.0 {
            return error(
                "badArguments",
                "nowMs must be a finite epoch-millisecond date.",
            );
        }
        let rows: Vec<Value> = match serde_json::from_str(rows_json) {
            Ok(rows) => rows,
            Err(e) => return error("badArguments", &e.to_string()),
        };
        let order: Vec<String> = match serde_json::from_str(order_json) {
            Ok(order) => order,
            Err(e) => return error("badArguments", &e.to_string()),
        };
        json!(
            ghostex_gx_chat_core::menus::limits_cards::limits_cards_in_order(
                &rows,
                ghostex_gx_chat_core::ChatContext::at(now_ms).now_millis(),
                &order,
            )
        )
        .to_string()
    });
    outcome.unwrap_or_else(|payload| error("panic", &panic_message(payload.as_ref())))
}

fn error(code: &str, message: &str) -> String {
    json!({ "error": { "code": code, "message": message } }).to_string()
}

fn panic_message(payload: &(dyn std::any::Any + Send)) -> String {
    payload
        .downcast_ref::<&str>()
        .map(|text| (*text).to_string())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "The chat core panicked.".to_string())
}
