//! Antigravity at Full permissions: agy runs its own Auto mode, and the requests agy's reviewer
//! escalates because the person must answer them (a `PreToolUse` hook's `force_ask`, the user's own
//! ask rules, Secure mode) are held as cards instead of being approved.
//!
//! CDXC:NativeApprovals 2026-12-11 DECISION: GitHub #1555, user answer Q1269 "Run Full on agy Auto". In agy's Default mode (where Full permissions used to run it) a request a hook forced to ask is byte-identical to any other request (measured on agy 1.5.28), so gxserver approved it. Only agy's Auto mode tags it (`_meta.antigravity.autoReview.trigger.type`, once the client declares `autoReview`), so Full permissions now runs agy in Auto and holds those triggers, as Claude holds a hook's `ask`. The user accepted the cost: commands agy's Auto runs on its own (measured: `rm -f`, `git push --force`) never reach Ghostex, so the delete check and the whole-folder refusal see only what agy escalates.
//! SEE-ALSO: server/src/acp/family_options.rs (`level_sync`, `runs_native_auto_at`), server/src/acp/host/ (initialize capability, the permission path, mode drift), server/src/acp/claude_flagged.rs (Claude's "needs your own answer").

use serde_json::{json, Value};

use super::AcpApprovalLevel;

const FAMILY: &str = "antigravity";

/// How every note of [`person_only_reason`] starts.
pub(crate) const PERSON_ONLY_START: &str = "Antigravity asked because ";

/// The `clientCapabilities._meta` that makes agy tag its reviewer's escalations.
pub(crate) fn client_capabilities_meta(family: &str) -> Option<Value> {
    (family == FAMILY).then(|| json!({ "antigravity": { "autoReview": true } }))
}

/// True when Ghostex's `level` runs agy in its own Auto mode.
pub(crate) fn runs_native_auto_at(family: &str, level: AcpApprovalLevel) -> bool {
    family == FAMILY && level == AcpApprovalLevel::FullAccess
}

/// The card note when agy escalated a request only the person may answer, or `None` when the
/// escalation is agy's own default policy (which Full permissions approves).
pub(crate) fn person_only_reason(family: &str, params: &Value) -> Option<String> {
    if family != FAMILY {
        return None;
    }
    let trigger = params.pointer("/_meta/antigravity/autoReview/trigger")?;
    let kind = trigger.get("type").and_then(Value::as_str)?.trim();
    let why = match kind {
        "force_ask_hook" => "Antigravity asked because a hook needs your own answer.",
        "effective_grant" => "Antigravity asked because your permission rules ask for this.",
        "secure_mode" => "Antigravity asked because Secure mode needs your own answer.",
        _ => return None,
    };
    let detail = trigger
        .get("detail")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|d| !d.is_empty());
    Some(match detail {
        Some(detail) => format!("{why}\n{detail}"),
        None => why.to_string(),
    })
}
